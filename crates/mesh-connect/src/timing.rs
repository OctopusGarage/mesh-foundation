//! Per-path latency observations. The caller selects the path, sample bounds,
//! validity window and deadline policy. Observations confer no authorization.
use std::time::Duration;

/// Smoothed round trip and mean deviation with one millisecond resolution floor.
#[derive(Clone, Copy, Debug)]
pub struct Latency {
    mean_ms: f64,
    variation_ms: f64,
}

impl Latency {
    /// Record one elapsed time. The first observation seeds the deviation.
    pub fn observe(slot: &mut Option<Self>, elapsed: Duration) {
        let sample = elapsed.as_secs_f64().max(0.001) * 1000.0;
        if let Some(e) = slot {
            e.variation_ms = 0.75 * e.variation_ms + 0.25 * (sample - e.mean_ms).abs();
            e.mean_ms = 0.875 * e.mean_ms + 0.125 * sample;
        } else {
            *slot = Some(Self {
                mean_ms: sample,
                variation_ms: sample / 2.0,
            });
        }
    }

    /// Smoothed latency plus four deviations, saturating at the duration limit.
    pub fn margin(&self) -> Duration {
        Duration::try_from_secs_f64((self.mean_ms + 4.0 * self.variation_ms) / 1000.0)
            .unwrap_or(Duration::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margin_tracks_jitter_and_handles_extreme_samples() {
        let mut path = None;
        Latency::observe(&mut path, Duration::from_millis(80));
        assert_eq!(path.unwrap().margin(), Duration::from_millis(240));
        Latency::observe(&mut path, Duration::from_millis(160));
        assert_eq!(path.unwrap().margin(), Duration::from_millis(290));
        let mut fast = None;
        Latency::observe(&mut fast, Duration::ZERO);
        assert_eq!(fast.unwrap().margin(), Duration::from_millis(3));
        Latency::observe(&mut fast, Duration::MAX);
        assert_eq!(fast.unwrap().margin(), Duration::MAX);
    }
}
