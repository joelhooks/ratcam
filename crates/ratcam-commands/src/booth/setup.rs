//! The automatic setup shot: one medium cut the first time the rat speaks in a call.
//!
//! ```text
//! waiting --a phrase starts, 2 s or more into the call--> medium --12 s--> wide, spent
//!    \-- call over | lease lapse | setting off | hat or lens change --> wide, spent
//! ```
//!
//! It needs no producer and reads no words. A call monitor says only that a call is up. The
//! acting layer already knows when a phrase starts, and the booth's `Stage` supplies the
//! framing, the timed return, the lease and the one-shot call id.

use super::stage::{Stage, Status};
use super::*;
use std::time::Instant;

/// The caller sees the wide shot for as long as any two camera beats must be apart.
pub const WIDE: u32 = GAP;

#[derive(Default)]
pub struct Setup {
    stage: Stage,
    call: String,
    /// This call has had its shot.
    spent: bool,
    speaking: bool,
}

impl Setup {
    /// The call is up. Repeat at least every 15 s; the first one starts the clock. A new id
    /// replaces a call whose end was lost. An old id never comes back.
    pub fn up(&mut self, call: &str, now: Instant) -> Result<(), String> {
        // Refuse before touching anything, so a bad message can't cost the live call its shot.
        Stage::valid(call)?;
        if call == self.call {
            // A call that lapsed, or that wore a hat, stays spent: nothing to renew.
            let _ = self.stage.beat(call, now);
            return Ok(());
        }
        if self.stage.knows(call) {
            return Err("this call is already over".into());
        }
        let _ = self.stage.end(&self.call, now);
        self.stage.open(call, now)?;
        self.call = call.into();
        self.spent = false;
        Ok(())
    }

    /// The call is over. Safe to repeat, and for a call this process never saw.
    pub fn down(&mut self, call: &str, now: Instant) -> Result<(), String> {
        Stage::valid(call)?;
        let _ = self.stage.end(call, now);
        Ok(())
    }

    /// The framing for the frame scheduled at `tick`; `None` is the plain feed. Switching the
    /// setting off returns to wide now, and switching it on waits for the next call.
    pub fn program(&mut self, on: bool, speaking: bool, tick: Instant, ready: bool) -> Option<Program> {
        // Cut on the start of a phrase, never in the middle of a word.
        let was = std::mem::replace(&mut self.speaking, speaking);
        let starts = speaking && !was;
        if !on {
            let _ = self.stage.end(&self.call, tick);
        } else if starts && ready && !self.spent {
            if let Some(frame) = self.stage.frame(tick).filter(|f| *f >= WIDE) {
                let cue = Cue::CameraCut { name: Shot::Medium };
                self.spent = self.stage.cue(&self.call, Beat { frame, cue }, tick).is_ok();
            }
        }
        self.stage.program(tick, ready)
    }

    pub fn status(&self) -> Status {
        self.stage.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const A: &str = "aaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbb";

    struct Call {
        setup: Setup,
        start: Instant,
    }

    impl Call {
        fn new() -> Call {
            let mut c = Call { setup: Setup::default(), start: Instant::now() };
            c.up(A, 0).unwrap();
            c
        }
        fn at(&self, f: u32) -> Instant {
            self.start + Duration::from_secs_f64((f as f64 + 0.5) / FPS as f64)
        }
        fn up(&mut self, call: &str, f: u32) -> Result<(), String> {
            let now = if f == 0 { self.start } else { self.at(f) };
            self.setup.up(call, now)
        }
        /// Run `frames`, talking where `talk` says so, with a heartbeat every 5 s.
        fn run(&mut self, frames: std::ops::Range<u32>, talk: impl Fn(u32) -> bool) -> Vec<Option<Program>> {
            frames
                .map(|f| {
                    if f % 150 == 0 {
                        let call = self.setup.call.clone();
                        let _ = self.up(&call, f);
                    }
                    self.setup.program(true, talk(f), self.at(f), true)
                })
                .collect()
        }
        fn cuts(&self) -> Vec<u32> {
            self.setup.status().journal.events.iter().map(|b| b.frame).collect()
        }
    }

    #[test]
    fn it_cuts_once_on_the_first_phrase_and_eases_back() {
        let mut c = Call::new();
        let p = c.run(0..900, |f| (90..130).contains(&f) || f >= 200);
        assert_eq!(c.cuts(), [90]);
        assert!(p[..90].iter().all(Option::is_none));
        assert_eq!(p[90].unwrap().zoom, framing(Shot::Medium).zoom);
        assert_eq!(p[90 + MEDIUM_TTL as usize - 1].unwrap().zoom, framing(Shot::Medium).zoom);
        let back = (90 + MEDIUM_TTL + RETURN_FRAMES) as usize;
        assert!(p[back - 1].is_some());
        assert!(p[back..].iter().all(Option::is_none), "wide for the rest of the call");
    }

    #[test]
    fn an_early_greeting_waits_for_the_next_phrase() {
        let mut c = Call::new();
        c.run(0..400, |f| (20..150).contains(&f) || f >= 170);
        assert_eq!(c.cuts(), [170]);
        let mut c = Call::new();
        c.run(0..400, |f| f >= WIDE);
        assert_eq!(c.cuts(), [WIDE]);
    }

    #[test]
    fn it_does_nothing_without_a_call_or_with_the_setting_off() {
        let start = Instant::now();
        let mut s = Setup::default();
        for f in 0..400 {
            assert_eq!(s.program(true, f % 100 > 50, start + Duration::from_millis(f * 33), true), None);
        }
        let mut c = Call::new();
        for f in 0..200 {
            assert_eq!(c.setup.program(false, f > 80, c.at(f), true), None);
        }
        // Switched on mid-call, it still waits for the next one.
        assert!(c.run(200..600, |f| f > 300).iter().all(Option::is_none));
        c.up(B, 600).unwrap();
        assert!(c.run(600..700, |f| f > 670)[71].is_some());
    }

    #[test]
    fn switching_it_off_or_hanging_up_eases_to_wide() {
        for off in [true, false] {
            let mut c = Call::new();
            let held = c.run(0..150, |f| f >= 90)[149].unwrap().zoom;
            if !off {
                c.setup.down(A, c.at(150)).unwrap();
                c.setup.down(A, c.at(150)).unwrap();
            }
            let mut prev = held;
            for f in 150..190 {
                let p = c.setup.program(!off, true, c.at(f), true);
                let zoom = p.map_or(1.0, |p| p.zoom);
                assert!(zoom >= prev && zoom - prev < 0.03);
                prev = zoom;
            }
            assert_eq!(prev, 1.0);
            assert_eq!(c.setup.status().phase, "idle");
        }
    }

    #[test]
    fn a_hat_spends_the_call() {
        let mut c = Call::new();
        assert_eq!(c.setup.program(true, false, c.at(1), false), None);
        assert!(c.run(2..400, |f| f > 90).iter().all(Option::is_none));
        assert!(c.up(A, 400).is_ok(), "heartbeats still land quietly");
        assert!(c.cuts().is_empty());
    }

    #[test]
    fn a_lost_end_never_blocks_the_next_call_and_an_old_one_never_returns() {
        let mut c = Call::new();
        assert!(c.run(0..100, |f| f >= 90)[99].is_some());
        c.up(B, 100).unwrap();
        assert_eq!(c.setup.program(true, true, c.at(100), true), None, "a new call opens wide");
        assert!(c.up(A, 101).is_err());
        c.setup.down(A, c.at(102)).unwrap();
        assert_eq!(c.setup.status().phase, "open", "a late end leaves the live call alone");
        assert!(c.run(103..300, |f| f >= 200)[97].is_some());
    }

    #[test]
    fn a_malformed_id_leaves_the_shot_alone() {
        let mut c = Call::new();
        assert!(c.run(0..100, |f| f >= 90)[99].is_some());
        for id in ["", "a", "+1 555 010 0000 000", &"a".repeat(129)] {
            assert!(Setup::default().up(id, c.start).is_err(), "refused with no call up too");
            assert!(c.up(id, 100).is_err());
            assert!(c.setup.down(id, c.at(100)).is_err());
        }
        assert_eq!(c.setup.status().phase, "open");
        assert_eq!(c.run(101..200, |_| true)[98].unwrap().zoom, framing(Shot::Medium).zoom);
    }

    #[test]
    fn a_dead_monitor_returns_to_wide() {
        let mut c = Call::new();
        // One heartbeat at frame 0, so the lease runs out at 450. The shot would last to 750.
        let p: Vec<_> = (0..500).map(|f| c.setup.program(true, f >= 390, c.at(f), true)).collect();
        assert!(p[390..450].iter().all(Option::is_some));
        assert!(p[480..].iter().all(Option::is_none));
        assert_eq!(c.setup.status().phase, "idle");
        c.up(A, 500).unwrap();
        assert!(c.run(501..900, |f| f > 700).iter().all(Option::is_none), "a lapsed call is not revived");
    }
}
