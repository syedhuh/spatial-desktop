use std::time::Instant;

const STATIC_TIMEOUT_SECS: u64 = 12;

/// Per-frame timing sample measured in microseconds.
#[derive(Debug, Clone, Copy)]
pub struct FrameSample {
    pub wgc_updated: bool,
    pub d3d11_copy_us: f64,
    pub sync_wait_us: f64,
    pub wgpu_render_us: f64,
    pub total_pipeline_us: f64,
}

/// Summary latency statistics converted to milliseconds.
#[derive(Debug, Clone, Copy)]
pub struct StatsSummary {
    pub count: usize,
    pub min_ms: f64,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

/// Computes exact min, mean, p50, p95, p99, and max (in ms) from microsecond timings.
pub fn summarize_us(samples_us: &[f64]) -> StatsSummary {
    if samples_us.is_empty() {
        return StatsSummary {
            count: 0,
            min_ms: 0.0,
            mean_ms: 0.0,
            p50_ms: 0.0,
            p95_ms: 0.0,
            p99_ms: 0.0,
            max_ms: 0.0,
        };
    }

    let mut sorted = samples_us.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len();
    let sum_us: f64 = sorted.iter().sum();

    let percentile = |pct: f64| -> f64 {
        let rank = ((pct / 100.0) * n as f64).ceil() as usize;
        let idx = rank.saturating_sub(1).min(n - 1);
        sorted[idx] / 1000.0
    };

    StatsSummary {
        count: n,
        min_ms: sorted[0] / 1000.0,
        mean_ms: (sum_us / n as f64) / 1000.0,
        p50_ms: percentile(50.0),
        p95_ms: percentile(95.0),
        p99_ms: percentile(99.0),
        max_ms: sorted[n - 1] / 1000.0,
    }
}

/// Collects frame timings across a run and produces the `OQ-01` comparison report.
#[derive(Debug, Clone)]
pub struct BenchmarkTracker {
    target_samples: Option<usize>,
    all_frames: Vec<FrameSample>,
    wgc_updated_frames: Vec<FrameSample>,
    started_at: Instant,
    last_wgc_update: Instant,
}

impl BenchmarkTracker {
    pub fn new(target_samples: Option<usize>) -> Self {
        let now = Instant::now();
        Self {
            target_samples,
            all_frames: Vec::new(),
            wgc_updated_frames: Vec::new(),
            started_at: now,
            last_wgc_update: now,
        }
    }

    pub fn record(&mut self, sample: FrameSample) {
        if sample.wgc_updated {
            self.last_wgc_update = Instant::now();
            self.wgc_updated_frames.push(sample);
        }
        self.all_frames.push(sample);
    }

    pub fn wgc_updated_count(&self) -> usize {
        self.wgc_updated_frames.len()
    }

    #[cfg(test)]
    pub fn total_count(&self) -> usize {
        self.all_frames.len()
    }

    pub fn target_samples(&self) -> Option<usize> {
        self.target_samples
    }

    pub fn recent_mean_total_ms(&self) -> f64 {
        if self.wgc_updated_frames.is_empty() {
            return 0.0;
        }
        let sum_us: f64 = self
            .wgc_updated_frames
            .iter()
            .map(|s| s.total_pipeline_us)
            .sum();
        (sum_us / self.wgc_updated_frames.len() as f64) / 1000.0
    }

    pub fn reset_target(&mut self, target_samples: Option<usize>) {
        let now = Instant::now();
        self.target_samples = target_samples;
        self.all_frames.clear();
        self.wgc_updated_frames.clear();
        self.started_at = now;
        self.last_wgc_update = now;
    }

    /// Completes once `target` live WGC frames are measured, or if no WGC frame arrives for 12 seconds.
    pub fn is_complete(&self) -> bool {
        let Some(target) = self.target_samples else {
            return false;
        };
        if target == 0 {
            return true;
        }
        self.wgc_updated_frames.len() >= target
            || (self.started_at.elapsed().as_secs() >= STATIC_TIMEOUT_SECS
                && self.last_wgc_update.elapsed().as_secs() >= STATIC_TIMEOUT_SECS)
    }

    pub fn format_report(
        &self,
        backend_name: &str,
        adapter_name: &str,
        sync_mode: &str,
        capture_res: (u32, u32),
    ) -> String {
        let primary: &[FrameSample] = if !self.wgc_updated_frames.is_empty() {
            &self.wgc_updated_frames
        } else {
            &self.all_frames
        };
        let label = if !self.wgc_updated_frames.is_empty() {
            "WGC-Updated Frames (Full Copy + Sync + Render)"
        } else {
            "Rendered Frames (No New WGC Damage Observed)"
        };

        let copy_us: Vec<f64> = primary.iter().map(|s| s.d3d11_copy_us).collect();
        let sync_us: Vec<f64> = primary.iter().map(|s| s.sync_wait_us).collect();
        let render_us: Vec<f64> = primary.iter().map(|s| s.wgpu_render_us).collect();
        let total_us: Vec<f64> = primary.iter().map(|s| s.total_pipeline_us).collect();

        let copy_stats = summarize_us(&copy_us);
        let sync_stats = summarize_us(&sync_us);
        let render_stats = summarize_us(&render_us);
        let total_stats = summarize_us(&total_us);

        let verdict = if total_stats.count == 0 {
            "NO SAMPLES RECORDED"
        } else if total_stats.p95_ms < 1.5 {
            "PASS (< 1.5 ms p95 target)"
        } else if total_stats.mean_ms < 1.5 {
            "PARTIAL PASS (mean < 1.5 ms, p95 >= 1.5 ms)"
        } else {
            "OVER BUDGET (>= 1.5 ms target)"
        };

        format!(
            "\n========================================================================\n\
             POC-01 Zero-Copy WGC -> wgpu Benchmark Report ({backend_name})\n\
             ========================================================================\n\
             GPU Adapter    : {adapter_name}\n\
             wgpu Backend   : {backend_name}\n\
             Cross-API Sync : {sync_mode}\n\
             Capture Res    : {}x{}\n\
             Sample Scope   : {label}\n\
             Counts         : {} WGC-updated frames / {} total rendered frames\n\
             ------------------------------------------------------------------------\n\
             Stage            |   min ms |  mean ms |   p50 ms |   p95 ms |   p99 ms |   max ms\n\
             -----------------+----------+----------+----------+----------+----------+---------\n\
             D3D11 Copy+Sig   | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4}\n\
             Cross-API Sync   | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4}\n\
             wgpu Render+Sub  | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4}\n\
             Total Pipeline   | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4} | {:8.4}\n\
             ------------------------------------------------------------------------\n\
             OQ-01 Verdict    : {verdict}\n\
             ========================================================================",
            capture_res.0,
            capture_res.1,
            self.wgc_updated_frames.len(),
            self.all_frames.len(),
            copy_stats.min_ms,
            copy_stats.mean_ms,
            copy_stats.p50_ms,
            copy_stats.p95_ms,
            copy_stats.p99_ms,
            copy_stats.max_ms,
            sync_stats.min_ms,
            sync_stats.mean_ms,
            sync_stats.p50_ms,
            sync_stats.p95_ms,
            sync_stats.p99_ms,
            sync_stats.max_ms,
            render_stats.min_ms,
            render_stats.mean_ms,
            render_stats.p50_ms,
            render_stats.p95_ms,
            render_stats.p99_ms,
            render_stats.max_ms,
            total_stats.min_ms,
            total_stats.mean_ms,
            total_stats.p50_ms,
            total_stats.p95_ms,
            total_stats.p99_ms,
            total_stats.max_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_us_computes_exact_percentiles_and_mean() {
        let samples: Vec<f64> = (1..=100).map(|v| (v as f64) * 10.0).collect();
        let summary = summarize_us(&samples);
        assert_eq!(summary.count, 100);
        assert!((summary.min_ms - 0.010).abs() < 1e-6);
        assert!((summary.mean_ms - 0.505).abs() < 1e-6);
        assert!((summary.p50_ms - 0.500).abs() < 1e-6);
        assert!((summary.p95_ms - 0.950).abs() < 1e-6);
        assert!((summary.p99_ms - 0.990).abs() < 1e-6);
        assert!((summary.max_ms - 1.000).abs() < 1e-6);
    }

    #[test]
    fn benchmark_tracker_completes_at_target_wgc_frames() {
        let mut tracker = BenchmarkTracker::new(Some(3));
        for i in 0..5 {
            tracker.record(FrameSample {
                wgc_updated: i % 2 == 0,
                d3d11_copy_us: 80.0,
                sync_wait_us: 10.0,
                wgpu_render_us: 250.0,
                total_pipeline_us: 340.0,
            });
        }
        assert_eq!(tracker.wgc_updated_count(), 3);
        assert_eq!(tracker.total_count(), 5);
        assert!(tracker.is_complete());
        assert!((tracker.recent_mean_total_ms() - 0.340).abs() < 1e-6);

        // Idle renders without WGC updates must NOT terminate the benchmark prematurely.
        let mut idle_tracker = BenchmarkTracker::new(Some(3));
        for _ in 0..2000 {
            idle_tracker.record(FrameSample {
                wgc_updated: false,
                d3d11_copy_us: 0.0,
                sync_wait_us: 0.0,
                wgpu_render_us: 200.0,
                total_pipeline_us: 200.0,
            });
        }
        assert!(!idle_tracker.is_complete());
    }
}
