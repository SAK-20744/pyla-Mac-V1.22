use crate::vision::Detection;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Store one duration per frame, never video pixels, trace data or actions.
#[derive(Default)]
pub struct Summary {
    times: Vec<f64>,
    player_frames: usize,
    over_budget: usize,
    terrain_frames: usize,
    providers: BTreeMap<&'static str, usize>,
    counts: BTreeMap<&'static str, usize>,
}

impl Summary {
    pub(super) fn observe(
        &mut self,
        ms: f64,
        fps: u32,
        provider: &'static str,
        labels: &[Detection],
        terrain: bool,
    ) {
        self.times.push(ms);
        self.over_budget += usize::from(ms * f64::from(fps) > 1000.);
        self.terrain_frames += usize::from(terrain);
        self.player_frames += usize::from(labels.iter().any(|o| o.label == "player"));
        *self.providers.entry(provider).or_default() += 1;
        for object in labels {
            *self.counts.entry(object.label).or_default() += 1;
        }
    }

    pub(super) fn finish(mut self, fps: u32) -> Value {
        // Called only after a successful, non-empty replay.
        let n = self.times.len();
        let first = self.times[0];
        self.times.sort_unstable_by(f64::total_cmp);
        let percentile = |p: usize| self.times[(n * p).div_ceil(100) - 1];
        json!({
            "frames":n, "frames_with_player":self.player_frames,
            "frames_with_terrain":self.terrain_frames,
            "detections":self.counts, "provider_frames":self.providers,
            "target_fps":fps,"frames_over_budget":self.over_budget,
            "processing_ms":{"first":first,"p50":percentile(50),"p95":percentile(95),"max":self.times[n-1]}
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_frames_separately_from_detections() {
        let mut summary = Summary::default();
        let player = Detection {
            label: "player",
            score: 0.9,
            point: [0.5; 2],
            bounds: [0.; 4],
        };
        summary.observe(60., 20, "cpu", &[player, player], true);
        summary.observe(50., 20, "cpu", &[], false);
        summary.observe(10., 20, "cpu", &[], false);
        let report = summary.finish(20);
        assert_eq!(report["frames_with_player"], 1);
        assert_eq!(report["detections"]["player"], 2);
        assert_eq!(report["frames_over_budget"], 1);
        assert_eq!(report["processing_ms"]["first"], 60.);
        assert_eq!(report["processing_ms"]["p50"], 50.);
        assert_eq!(report["processing_ms"]["p95"], 60.);
    }
}
