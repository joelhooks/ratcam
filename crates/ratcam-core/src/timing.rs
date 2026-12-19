//! Per-stage frame-budget timing.

use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Debug, Default)]
pub struct FrameBudget {
    /// Target frame time in ms (33.3 at 30 fps).
    pub budget_ms: f64,
    samples: BTreeMap<String, Vec<f64>>,
}

#[derive(Debug, Serialize)]
pub struct StageStats {
    pub n: usize,
    pub mean_ms: f64,
    pub median_ms: f64,
    pub p90_ms: f64,
    pub max_ms: f64,
    /// Share of the frame budget this stage uses at its median.
    pub budget_share: f64,
}

impl FrameBudget {
    pub fn new(fps: f64) -> FrameBudget {
        FrameBudget { budget_ms: 1000.0 / fps, samples: BTreeMap::new() }
    }
    pub fn start(&self) -> Instant {
        Instant::now()
    }
    pub fn stop(&mut self, stage: &str, t0: Instant) -> f64 {
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.record(stage, ms);
        ms
    }
    pub fn record(&mut self, stage: &str, ms: f64) {
        self.samples.entry(stage.to_string()).or_default().push(ms);
    }
    pub fn clear(&mut self) {
        self.samples.clear();
    }
    pub fn stats(&self) -> BTreeMap<String, StageStats> {
        self.samples
            .iter()
            .map(|(k, v)| {
                let mut s = v.clone();
                s.sort_by(|a, b| a.total_cmp(b));
                let pct = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
                let median = pct(0.5);
                (
                    k.clone(),
                    StageStats {
                        n: s.len(),
                        mean_ms: s.iter().sum::<f64>() / s.len() as f64,
                        median_ms: median,
                        p90_ms: pct(0.9),
                        max_ms: *s.last().unwrap(),
                        budget_share: median / self.budget_ms,
                    },
                )
            })
            .collect()
    }
    pub fn report(&self) -> String {
        let mut o = format!("{:<22} {:>9} {:>9} {:>9} {:>8}\n", "stage", "median", "p90", "max", "budget");
        for (k, s) in self.stats() {
            o += &format!(
                "{:<22} {:>7.2}ms {:>7.2}ms {:>7.2}ms {:>7.0}%\n",
                k,
                s.median_ms,
                s.p90_ms,
                s.max_ms,
                s.budget_share * 100.0
            );
        }
        o
    }
}
