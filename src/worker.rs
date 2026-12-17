//! Process-level memory trend across requests. In FPM (or any long-lived
//! worker) PHP frees its heap after every request, so growth of the process
//! resident set from one request to the next points at leaks in extensions or
//! persistent allocations, which userland memory metrics cannot see.

use std::collections::VecDeque;
use std::sync::Mutex;

/// Requests ignored while caches warm up (opcache, autoloaders, ...).
pub const WARMUP_REQUESTS: u64 = 10;
/// Samples kept for the trend.
pub const WINDOW: usize = 100;
/// Samples needed before a verdict is given.
pub const MIN_SAMPLES: usize = 30;
/// Growth per request (bytes) below which nothing is flagged.
pub const MIN_SLOPE: f64 = 4096.0;
/// Minimum linear fit quality for a flag (see `analyze` for the step guard).
pub const MIN_R2: f64 = 0.7;

#[derive(Clone, Debug, PartialEq)]
pub struct Trend {
    pub samples: usize,
    pub slope_bytes_per_request: f64,
    pub r_squared: f64,
    pub suspected_leak: bool,
}

/// Least-squares fit through (index, bytes): returns (slope, r^2).
fn fit(samples: &[u64]) -> (f64, f64) {
    let nf = samples.len() as f64;
    let mean_x = (nf - 1.0) / 2.0;
    let mean_y = samples.iter().map(|&y| y as f64).sum::<f64>() / nf;
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for (i, &y) in samples.iter().enumerate() {
        let dx = i as f64 - mean_x;
        let dy = y as f64 - mean_y;
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    let slope = sxy / sxx;
    let r2 = if syy == 0.0 {
        0.0
    } else {
        (sxy * sxy) / (sxx * syy)
    };
    (slope, r2)
}

/// Trend over the resident-set samples. A leak must grow in *both* halves of
/// the window: a one-off step (cache filled once) fits a line with r^2 ~ 0.75
/// but is flat in the second half, so it is not flagged.
pub fn analyze(samples: &[u64]) -> Option<Trend> {
    let n = samples.len();
    if n < MIN_SAMPLES {
        return None;
    }
    let (slope, r2) = fit(samples);
    let (first, _) = fit(&samples[..n / 2]);
    let (second, _) = fit(&samples[n / 2..]);
    let half_min = MIN_SLOPE / 2.0;
    Some(Trend {
        samples: n,
        slope_bytes_per_request: slope,
        r_squared: r2,
        suspected_leak: slope >= MIN_SLOPE
            && r2 >= MIN_R2
            && first >= half_min
            && second >= half_min,
    })
}

/// Resident set size from the text of `/proc/self/status` (`VmRSS: 1234 kB`).
pub fn parse_vmrss(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// Current resident set size in bytes (Linux only).
pub fn read_rss() -> Option<u64> {
    parse_vmrss(&std::fs::read_to_string("/proc/self/status").ok()?)
}

#[derive(Default)]
pub struct WorkerState {
    pub requests: u64,
    samples: VecDeque<u64>,
}

impl WorkerState {
    /// Registers a finished request and returns the current verdict.
    pub fn record(&mut self, rss_end: Option<u64>) -> Option<Trend> {
        self.requests += 1;
        if let Some(rss) = rss_end {
            if self.requests > WARMUP_REQUESTS {
                if self.samples.len() == WINDOW {
                    self.samples.pop_front();
                }
                self.samples.push_back(rss);
            }
        }
        let v: Vec<u64> = self.samples.iter().copied().collect();
        analyze(&v)
    }
}

static WORKER: Mutex<Option<WorkerState>> = Mutex::new(None);

/// Summary for the request that just ended.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkerSummary {
    pub requests_seen: u64,
    pub trend: Option<Trend>,
}

pub fn record_request(rss_end: Option<u64>) -> WorkerSummary {
    let mut g = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let st = g.get_or_insert_with(WorkerState::default);
    let trend = st.record(rss_end);
    WorkerSummary {
        requests_seen: st.requests,
        trend,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn vmrss_parsing() {
        let s = "Name:\tphp\nVmPeak:\t  99999 kB\nVmRSS:\t   20480 kB\nThreads:\t1\n";
        assert_eq!(parse_vmrss(s), Some(20480 * 1024));
        assert_eq!(parse_vmrss("Name: x\n"), None);
        assert_eq!(parse_vmrss("VmRSS: abc kB\n"), None);
    }

    #[test]
    fn too_few_samples_gives_no_verdict() {
        assert_eq!(analyze(&vec![MB; MIN_SAMPLES - 1]), None);
    }

    #[test]
    fn steady_growth_is_a_leak() {
        let s: Vec<u64> = (0..60).map(|i| 50 * MB + i * 20_000).collect();
        let t = analyze(&s).unwrap();
        assert!((t.slope_bytes_per_request - 20_000.0).abs() < 1.0);
        assert!(t.r_squared > 0.99);
        assert!(t.suspected_leak);
    }

    #[test]
    fn flat_with_noise_is_not_a_leak() {
        let s: Vec<u64> = (0..60u64)
            .map(|i| 50 * MB + (i * 7919 % 13) * 4096)
            .collect();
        let t = analyze(&s).unwrap();
        assert!(!t.suspected_leak, "{t:?}");
    }

    #[test]
    fn one_time_step_is_not_a_leak() {
        // A cache fills once and memory stays flat afterwards.
        let s: Vec<u64> = (0..60)
            .map(|i| if i < 30 { 50 * MB } else { 60 * MB })
            .collect();
        let t = analyze(&s).unwrap();
        assert!(t.slope_bytes_per_request > MIN_SLOPE);
        assert!(!t.suspected_leak, "{t:?}");
    }

    #[test]
    fn slow_growth_below_threshold_is_not_flagged() {
        let s: Vec<u64> = (0..60).map(|i| 50 * MB + i * 100).collect();
        assert!(!analyze(&s).unwrap().suspected_leak);
    }

    #[test]
    fn constant_series_has_zero_fit_and_no_flag() {
        let t = analyze(&vec![MB; 40]).unwrap();
        assert_eq!(t.r_squared, 0.0);
        assert!(!t.suspected_leak);
    }

    #[test]
    fn warmup_requests_are_not_sampled_and_window_is_bounded() {
        let mut w = WorkerState::default();
        for _ in 0..WARMUP_REQUESTS {
            assert_eq!(w.record(Some(MB)), None);
        }
        assert_eq!(w.samples.len(), 0);
        for i in 0..(WINDOW as u64 + 50) {
            w.record(Some(MB + i));
        }
        assert_eq!(w.samples.len(), WINDOW);
        assert_eq!(w.requests, WARMUP_REQUESTS + WINDOW as u64 + 50);
    }

    #[test]
    fn missing_rss_still_counts_requests() {
        let mut w = WorkerState::default();
        w.record(None);
        assert_eq!(w.requests, 1);
        assert_eq!(w.samples.len(), 0);
    }
}
