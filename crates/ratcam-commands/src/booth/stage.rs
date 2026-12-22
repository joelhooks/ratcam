//! The live end of the booth: one call at a time, driven by the local bridge.
//!
//! ```text
//! idle --open(new id)--> open --end | lease lapse | rig not ready--> closing --1 s--> idle
//! ```
//!
//! The renderer trusts nothing upstream to clean up. It re-runs every guard on each cue, and
//! its own lease returns the camera to wide if the bridge, producer or call monitor dies.
//! Shots and graphics also expire on their own timers, inside the guard state.
//!
//! Cues carry the frame at which the bridge admitted them, so both ends judge the same
//! numbers. A late cue is drawn from that frame, a step or two into its ease; past
//! `LATE` it is refused, because a late punchline is worse than none.

use super::*;
use std::time::{Duration, Instant};

/// Admission ends this long after the last heartbeat.
pub const LEASE: Duration = Duration::from_secs(15);
/// Oldest cue still worth drawing (133 ms).
pub const LATE: u32 = 4;
/// Frames the bridge's clock may lead this one by.
const EARLY: u32 = 1;
/// Longest call the guards count (24 h). A live call has no take length.
const CALL_FRAMES: u32 = 24 * 60 * 60 * FPS;

#[derive(Default)]
pub struct Stage {
    phase: Phase,
    /// Every id opened by this process. A closed call never gets a second budget.
    opened: Vec<String>,
    refused: u32,
    last: Vec<Beat>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Open { start: Instant, lease: Instant, guard: Recorder },
    Closing { start: Instant, from: Program, at: u32 },
}

/// What an operator may see. Never the call id.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Status {
    pub phase: &'static str,
    pub guards: &'static str,
    /// Cues this call has had refused here after the bridge admitted them.
    pub refused: u32,
    /// Accepted beats of the current or last call, as a replayable journal.
    pub journal: Journal,
}

/// The plain feed's framing. Every path leaves it alone, so wide frames never pass through `aim`.
pub(crate) fn wide() -> Program {
    let Framing { zoom, at } = framing(Shot::Wide);
    Program { zoom, at, graphic: 0.0, id: None }
}

/// Call-relative 30 Hz frame.
fn frame(start: Instant, now: Instant) -> u32 {
    let f = now.saturating_duration_since(start).as_secs_f64() * FPS as f64;
    // Snap only rounding error at an exact frame boundary, as the bridge does.
    (f + 1e-6).floor().min(CALL_FRAMES as f64) as u32
}

impl Recorder {
    fn live() -> Recorder {
        Recorder { frames: CALL_FRAMES, beats: Vec::new(), counted: None, count: 0, zooms: 0, state: State::new() }
    }

    fn program(&self, f: u32) -> Program {
        let mut s = self.state;
        s.expire(f.saturating_add(1));
        s.program(f)
    }
}

impl Stage {
    /// Whether `call` could be a call id at all.
    pub(super) fn valid(call: &str) -> Result<(), String> {
        let ok = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
        if !(16..=128).contains(&call.len()) || !call.bytes().all(ok) {
            return Err("a call id is 16 to 128 letters, digits, _ or -".into());
        }
        Ok(())
    }

    pub fn open(&mut self, call: &str, now: Instant) -> Result<(), String> {
        Self::valid(call)?;
        self.lapse(now);
        if matches!(self.phase, Phase::Open { .. }) {
            return Err("another call is open".into());
        }
        if self.knows(call) {
            return Err("this call has already been opened".into());
        }
        self.opened.push(call.into());
        self.refused = 0;
        self.last.clear();
        self.phase = Phase::Open { start: now, lease: now + LEASE, guard: Recorder::live() };
        Ok(())
    }

    /// Whether this process has ever opened `call`.
    pub(super) fn knows(&self, call: &str) -> bool {
        self.opened.iter().any(|c| c == call)
    }

    /// The open call's frame at `now`.
    pub(super) fn frame(&self, now: Instant) -> Option<u32> {
        match self.phase {
            Phase::Open { start, .. } => Some(frame(start, now)),
            _ => None,
        }
    }

    fn current(&mut self, call: &str, now: Instant) -> Result<(), String> {
        self.lapse(now);
        let open = matches!(self.phase, Phase::Open { .. }) && self.opened.last().is_some_and(|c| c == call);
        if open { Ok(()) } else { Err("no such open call".into()) }
    }

    pub fn beat(&mut self, call: &str, now: Instant) -> Result<(), String> {
        self.current(call, now)?;
        if let Phase::Open { lease, .. } = &mut self.phase {
            *lease = now + LEASE;
        }
        Ok(())
    }

    pub fn cue(&mut self, call: &str, b: Beat, now: Instant) -> Result<(), String> {
        self.current(call, now)?;
        let Phase::Open { start, guard, .. } = &mut self.phase else { return Ok(()) };
        let f = frame(*start, now);
        let verdict = if b.frame > f + EARLY {
            Err(format!("frame {} is ahead of the call at {f}", b.frame))
        } else if b.frame.saturating_add(LATE) < f {
            Err(format!("frame {} is late; the call is at {f}", b.frame))
        } else {
            guard.offer(b)
        };
        match verdict {
            Ok(()) => self.last.push(b),
            Err(_) => self.refused += 1,
        }
        verdict
    }

    pub fn end(&mut self, call: &str, now: Instant) -> Result<(), String> {
        self.current(call, now)?;
        self.close(now);
        Ok(())
    }

    /// Ease to wide from whatever is on screen. A half-revealed graphic just fades.
    fn close(&mut self, now: Instant) {
        if let Phase::Open { start, guard, .. } = &self.phase {
            let at = frame(*start, now);
            self.phase = Phase::Closing { start: *start, from: guard.program(at), at };
        }
    }

    fn lapse(&mut self, now: Instant) {
        if matches!(self.phase, Phase::Open { lease, .. } if now >= lease) {
            self.close(now);
        }
    }

    /// The framing for the frame scheduled at `tick`, or `None` for the undirected path.
    /// `ready` is false once the rig can't be framed (lens, pack or a hat changed mid-call).
    pub fn program(&mut self, tick: Instant, ready: bool) -> Option<Program> {
        self.lapse(tick);
        if !ready {
            // Nothing sensible to ease on a changed lens, so drop straight to the plain feed.
            self.phase = Phase::Idle;
        }
        let p = match &self.phase {
            Phase::Idle => return None,
            Phase::Open { start, guard, .. } => guard.program(frame(*start, tick)),
            Phase::Closing { start, from, at } => {
                let t = frame(*start, tick).saturating_sub(*at);
                if t >= RETURN_FRAMES {
                    self.phase = Phase::Idle;
                    return None;
                }
                let (k, w) = (ease(t as f32 / RETURN_FRAMES as f32), wide());
                let graphic = from.graphic * (1.0 - ease(t as f32 / FADE_FRAMES as f32));
                Program {
                    zoom: lerp(from.zoom, w.zoom, k),
                    at: [lerp(from.at[0], w.at[0], k), lerp(from.at[1], w.at[1], k)],
                    graphic,
                    id: from.id.filter(|_| graphic > 0.0),
                }
            }
        };
        (p != wide()).then_some(p)
    }

    pub fn status(&self) -> Status {
        Status {
            phase: match self.phase {
                Phase::Idle => "idle",
                Phase::Open { .. } => "open",
                Phase::Closing { .. } => "closing",
            },
            guards: GUARDS,
            refused: self.refused,
            journal: Journal { version: VERSION, fps: FPS, events: self.last.clone() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbb";
    const MEDIUM: Cue = Cue::CameraCut { name: Shot::Medium };
    const CLOSE: Cue = Cue::CameraCut { name: Shot::Close };
    const PUSH: Cue = Cue::CameraPushIn {};
    const SHOW: Cue = Cue::GraphicShow { id: GraphicId::BargainBin };
    const HIDE: Cue = Cue::GraphicHide {};

    struct Clock(Instant);
    impl Clock {
        /// The middle of call frame `f`.
        fn at(&self, f: u32) -> Instant {
            self.0 + Duration::from_secs_f64((f as f64 + 0.5) / FPS as f64)
        }
    }

    fn open() -> (Stage, Clock) {
        let c = Clock(Instant::now());
        let mut s = Stage::default();
        s.open(A, c.0).unwrap();
        (s, c)
    }

    fn keep(s: &mut Stage, c: &Clock, f: u32) {
        s.beat(A, c.at(f)).unwrap();
    }

    #[test]
    fn no_call_and_a_settled_wide_use_the_undirected_path() {
        let c = Clock(Instant::now());
        assert_eq!(Stage::default().program(c.at(9), true), None);
        let (mut s, c) = open();
        assert_eq!(s.program(c.at(0), true), None);
        s.cue(A, Beat { frame: 1, cue: MEDIUM }, c.at(1)).unwrap();
        assert_eq!(s.program(c.at(1), true).unwrap().zoom, framing(Shot::Medium).zoom);
        s.cue(A, Beat { frame: 61, cue: Cue::CameraCut { name: Shot::Wide } }, c.at(61)).unwrap();
        assert_eq!(s.program(c.at(61), true), None);
    }

    #[test]
    fn a_call_id_opens_once_and_only_one_call_is_open() {
        let (mut s, c) = open();
        assert!(s.open(B, c.at(1)).is_err());
        assert!(s.open(A, c.at(1)).is_err());
        s.end(A, c.at(2)).unwrap();
        assert!(s.open(A, c.at(3)).is_err());
        s.open(B, c.at(3)).unwrap();
        for f in [s.beat(A, c.at(4)), s.end(A, c.at(4)), s.cue(A, Beat { frame: 4, cue: MEDIUM }, c.at(4))] {
            assert!(f.is_err());
        }
        for bad in ["", "short", "has space in it....", &"x".repeat(129)] {
            assert!(Stage::default().open(bad, c.0).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_lease_closes_a_call_whose_bridge_died() {
        let (mut s, c) = open();
        s.cue(A, Beat { frame: 300, cue: MEDIUM }, c.at(300)).unwrap();
        assert!(s.program(c.at(448), true).is_some());
        assert_eq!(s.status().phase, "open");
        let held = s.program(c.at(448), true).unwrap().zoom;
        assert_eq!(s.program(c.at(450), true).unwrap().zoom, held, "the ease starts from the held frame");
        assert_eq!(s.status().phase, "closing");
        assert!(s.beat(A, c.at(451)).is_err(), "a lapsed call is not revived");
        assert!(s.program(c.at(465), true).unwrap().zoom > held);
        assert_eq!(s.program(c.at(480), true), None);
        assert_eq!(s.status().phase, "idle");
    }

    #[test]
    fn heartbeats_hold_the_call_but_never_a_shot() {
        let (mut s, c) = open();
        s.cue(A, Beat { frame: 0, cue: CLOSE }, c.at(0)).unwrap();
        for f in (0..900).step_by(150) {
            keep(&mut s, &c, f);
        }
        assert!(s.program(c.at(238), true).is_some());
        assert_eq!(s.program(c.at(280), true), None);
        assert_eq!(s.status().phase, "open");
    }

    #[test]
    fn late_early_and_forged_frames_are_refused() {
        let (mut s, c) = open();
        for f in [100 - LATE - 1, 102, 100_000, u32::MAX] {
            assert!(s.cue(A, Beat { frame: f, cue: MEDIUM }, c.at(100)).is_err(), "{f}");
        }
        assert_eq!(s.status().refused, 4);
        assert_eq!(s.program(c.at(100), true), None);
        s.cue(A, Beat { frame: 100 - LATE, cue: MEDIUM }, c.at(100)).unwrap();
        assert!(s.program(c.at(100), true).is_some());
    }

    #[test]
    fn the_renderer_enforces_the_budget_without_the_bridge() {
        let (mut s, c) = open();
        let mut taken = 0;
        for i in 0..40 {
            let f = i * 60;
            keep(&mut s, &c, f);
            taken += s.cue(A, Beat { frame: f, cue: if i % 2 == 0 { MEDIUM } else { CLOSE } }, c.at(f)).is_ok() as usize;
        }
        assert_eq!(taken, MAX_BEATS);
    }

    #[test]
    fn a_changed_rig_drops_the_program_for_good() {
        let (mut s, c) = open();
        s.cue(A, Beat { frame: 0, cue: CLOSE }, c.at(0)).unwrap();
        assert_eq!(s.program(c.at(1), false), None);
        assert_eq!(s.program(c.at(2), true), None);
        assert!(s.beat(A, c.at(3)).is_err());
    }

    #[test]
    fn ending_anywhere_eases_out_without_a_jump() {
        let cues = [(0, MEDIUM), (60, SHOW), (105, HIDE), (135, PUSH)];
        for stop in 0..400 {
            let (mut s, c) = open();
            let mut prev = wide();
            for f in 0..stop + RETURN_FRAMES + 5 {
                for (at, cue) in cues.iter().filter(|(at, _)| *at == f && f < stop) {
                    s.cue(A, Beat { frame: *at, cue: *cue }, c.at(f)).unwrap();
                    prev = if f == 0 { s.program(c.at(0), true).unwrap() } else { prev };
                }
                if f == stop {
                    s.end(A, c.at(f)).unwrap();
                }
                let p = s.program(c.at(f), true).unwrap_or_else(wide);
                if f >= stop {
                    // The steepest ordinary move is the 18-frame re-aim and the 12-frame fade.
                    assert!((p.zoom - prev.zoom).abs() < 0.03, "zoom at {f} after ending at {stop}");
                    assert!((p.at[0] - prev.at[0]).abs() < 0.02, "aim at {f} after ending at {stop}");
                    assert!((p.graphic - prev.graphic).abs() < 0.13, "box at {f} after ending at {stop}");
                }
                prev = p;
            }
            assert_eq!(s.status().phase, "idle", "ended at {stop}");
        }
    }

    /// Transport delay must change neither a verdict nor the saved journal.
    #[test]
    fn delayed_delivery_matches_the_recorder_and_replays() {
        let mut seed = 19u32;
        let mut roll = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        for _ in 0..200 {
            let (mut s, c) = open();
            let mut reference = Recorder::new(MAX_FRAMES).unwrap();
            let mut f = 0;
            for _ in 0..24 {
                f += [1, 45, 59, 60, 61, 90, 210, 240, 270, 360][roll(10) as usize];
                let cue = [MEDIUM, CLOSE, Cue::CameraCut { name: Shot::Wide }, PUSH, SHOW, HIDE][roll(6) as usize];
                let b = Beat { frame: f, cue };
                let arrival = c.at(f + roll(LATE + 1));
                s.beat(A, c.at(f)).unwrap();
                assert_eq!(s.cue(A, b, arrival).is_ok(), reference.offer(b).is_ok());
            }
            let j = s.status().journal;
            assert_eq!(j, reference.journal());
            let director = Director::new(j, MAX_FRAMES).unwrap();
            for g in f + LATE..f + 100 {
                assert_eq!(s.program(c.at(g), true).unwrap_or_else(wide), director.at(g));
            }
        }
    }
}
