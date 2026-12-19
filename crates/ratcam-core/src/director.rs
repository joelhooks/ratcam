//! The director turns a performance into rig params at any time t.
//! Explicit mode plays the file's tracks as written (the rat test). Behaviour
//! mode runs the sim from the file's cues and layers explicit tracks on top.

use crate::behaviour::Sim;
use crate::character::CharacterPack;
use crate::perf::Performance;
use crate::rig::{RigLimits, RigParams};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Explicit,
    Behaviour,
}

pub struct Director {
    pub perf: Performance,
    pub mode: Mode,
    pub sim: Option<Sim>,
    limits: RigLimits,
}

impl Director {
    pub fn new(pack: &CharacterPack, perf: Performance, mode: Mode) -> Director {
        let sim = (mode == Mode::Behaviour).then(|| {
            let mut s = Sim::new(pack, perf.seed);
            s.schedule(&perf.cues);
            s
        });
        Director { perf, mode, sim, limits: pack.rig.limits.clone() }
    }

    pub fn rig_at(&mut self, t: f64) -> RigParams {
        let mut r = self.perf.eval_explicit(t);
        if let Some(sim) = self.sim.as_mut() {
            r.add_all(&sim.advance_to(t));
        }
        r.clamped(&self.limits)
    }
}
