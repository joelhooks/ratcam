//! Gaze timing rules: the behaviour that makes eye contact feel alive.
//!
//! R1 listening holds mutual gaze most of the time (≥ 70%).
//! R2 entering think breaks gaze within 350 ms.
//! R3 talk start and phrase boundaries bring the eyes back to the lens within 300 ms.
//! R4 while fixating, micro-saccades come every 250–700 ms.
//! R5 eyes lead the head: on a big shift the eyes land before the head is halfway.
//! R6 blinks: never closer than the refractory gap; big gaze shifts and phrase
//!    boundaries trigger a blink within one tick.

use ratcam_core::behaviour::{SIM_DT, Sim, State};
use ratcam_core::character::CharacterPack;
use ratcam_core::perf::Cue;

fn pack() -> CharacterPack {
    let text = include_str!("../../../characters/shitrat/character.json");
    serde_json::from_str(text).expect("character.json parses")
}

fn run_until(sim: &mut Sim, t: f64) {
    while sim.t < t {
        sim.step();
    }
}

#[test]
fn r1_listen_holds_mutual_gaze() {
    for seed in 1..=8 {
        let mut sim = Sim::new(&pack(), seed);
        sim.cue(&Cue::State(State::Listen));
        let (mut on, mut total) = (0, 0);
        while sim.t < 30.0 {
            sim.step();
            total += 1;
            if sim.gaze.on_lens(2.5) {
                on += 1;
            }
        }
        let frac = on as f64 / total as f64;
        assert!(frac >= 0.70, "seed {seed}: mutual gaze {frac:.2} < 0.70");
        assert!(frac < 0.99, "seed {seed}: never glanced away ({frac:.2}) — reads as a stare");
    }
}

#[test]
fn r2_think_breaks_gaze_quickly() {
    for seed in 1..=8 {
        let mut sim = Sim::new(&pack(), seed);
        sim.cue(&Cue::State(State::Listen));
        run_until(&mut sim, 2.0);
        let t0 = sim.t;
        sim.cue(&Cue::State(State::Think));
        let mut broke_at = None;
        while sim.t < t0 + 1.0 {
            sim.step();
            if !sim.gaze.on_lens(5.0) {
                broke_at = Some(sim.t - t0);
                break;
            }
        }
        let dt = broke_at.unwrap_or_else(|| panic!("seed {seed}: think never broke gaze"));
        assert!(dt <= 0.35, "seed {seed}: gaze broke after {dt:.3}s");
        // and it stays away while thinking
        run_until(&mut sim, t0 + 1.5);
        assert!(!sim.gaze.on_lens(5.0), "seed {seed}: drifted back to the lens mid-thought");
    }
}

#[test]
fn r3_talk_and_phrase_return_to_lens() {
    for seed in 1..=8 {
        let mut sim = Sim::new(&pack(), seed);
        sim.cue(&Cue::State(State::Think));
        run_until(&mut sim, 1.5);
        assert!(!sim.gaze.on_lens(5.0));
        let t0 = sim.t;
        sim.cue(&Cue::Speak { until: t0 + 2.0, rate: 4.5 });
        let mut back = None;
        while sim.t < t0 + 1.0 {
            sim.step();
            if sim.gaze.on_lens(2.5) {
                back = Some(sim.t - t0);
                break;
            }
        }
        let dt = back.unwrap_or_else(|| panic!("seed {seed}: talk did not return gaze"));
        assert!(dt <= 0.30, "seed {seed}: returned after {dt:.3}s");

        // phrase boundary after a mid-sentence look-away
        sim.cue(&Cue::Look { yaw: 14.0, pitch: -4.0 });
        let until = sim.t + 0.6;
        run_until(&mut sim, until);
        let t1 = sim.t;
        sim.cue(&Cue::Phrase);
        let mut back = None;
        while sim.t < t1 + 1.0 {
            sim.step();
            if sim.gaze.on_lens(2.5) {
                back = Some(sim.t - t1);
                break;
            }
        }
        assert!(back.expect("phrase returns gaze") <= 0.30);
    }
}

#[test]
fn r4_micro_saccade_intervals() {
    use ratcam_core::behaviour::layers_test_support::*;
    let mut sim = Sim::new(&pack(), 3);
    sim.cue(&Cue::State(State::Talk)); // talk: no glance-aways, pure fixation
    run_until(&mut sim, 20.0);
    let micros: Vec<f64> = micro_saccade_times(&sim);
    assert!(micros.len() > 20, "too few micro-saccades: {}", micros.len());
    for w in micros.windows(2) {
        let gap = w[1] - w[0];
        assert!((0.25 - SIM_DT..=0.70 + SIM_DT).contains(&gap), "micro-saccade gap {gap:.3}s");
    }
}

#[test]
fn r5_eyes_lead_head() {
    let mut sim = Sim::new(&pack(), 5);
    sim.cue(&Cue::State(State::Talk));
    run_until(&mut sim, 1.0);
    let t0 = sim.t;
    let target = [16.0f32, 0.0];
    sim.cue(&Cue::Look { yaw: target[0], pitch: target[1] });
    let head_goal = sim.tuning.head_share * target[0];
    let (mut eye_at, mut head_at) = (None, None);
    while sim.t < t0 + 1.0 {
        sim.step();
        if eye_at.is_none() && sim.gaze.eye[0] >= 0.9 * target[0] {
            eye_at = Some(sim.t - t0);
        }
        if head_at.is_none() && sim.gaze.head[0] >= 0.5 * head_goal {
            head_at = Some(sim.t - t0);
        }
    }
    let (e, h) = (eye_at.unwrap(), head_at.unwrap());
    assert!(e < h, "eyes landed at {e:.3}s, head half-way at {h:.3}s");
    assert!(e <= 0.12, "saccade too slow: {e:.3}s");
}

#[test]
fn r6_blink_rules() {
    use ratcam_core::behaviour::layers_test_support::*;
    for seed in 1..=8 {
        let mut sim = Sim::new(&pack(), seed);
        sim.cue(&Cue::State(State::Listen));
        run_until(&mut sim, 3.0);
        // big shift → blink within a tick
        let t0 = sim.t;
        sim.cue(&Cue::Look { yaw: 18.0, pitch: -6.0 });
        let first_after = blink_times(&sim).into_iter().find(|&t| t >= t0 - 1e-9);
        if let Some(t) = first_after {
            assert!(t - t0 <= SIM_DT + 1e-9, "seed {seed}: gaze-shift blink late by {:.3}s", t - t0);
        } else {
            // only allowed if a blink just happened (refractory)
            let last = blink_times(&sim).into_iter().filter(|&t| t < t0).last().unwrap_or(-10.0);
            assert!(t0 - last < sim.tuning.blink_refractory_s as f64, "seed {seed}: no blink on a big gaze shift");
        }
        run_until(&mut sim, 40.0);
        let ts = blink_times(&sim);
        assert!(ts.len() >= 6, "seed {seed}: only {} blinks in 40 s", ts.len());
        for w in ts.windows(2) {
            assert!(w[1] - w[0] >= sim.tuning.blink_refractory_s as f64 - 1e-9, "seed {seed}: blinks {:.3}s apart", w[1] - w[0]);
        }
    }
}

#[test]
fn deterministic_for_a_seed() {
    let run = |seed| {
        let mut sim = Sim::new(&pack(), seed);
        sim.cue(&Cue::State(State::Listen));
        run_until(&mut sim, 5.0);
        sim.current()
    };
    assert_eq!(run(7), run(7));
    assert_ne!(run(7), run(8));
}
