//! Fixed-space distributions, including a full day at 20 Hz.
use comfort::prelude::{ComfortError, ComfortResult};
use std::time::Duration;

pub(super) struct Histogram {
    bins: Vec<u32>,
    pub count: u64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            bins: vec![0; 50_001],
            count: 0,
        }
    }
}

impl Histogram {
    pub(super) fn record(&mut self, value: Duration) {
        // Exact microsecond bins to the gate, then 100 us bins up to 1.04 s.
        let us = value.as_nanos().div_ceil(1000).min(1_040_000) as usize;
        let bin = us.min(40_000) + us.saturating_sub(40_000).div_ceil(100);
        self.bins[bin] += 1;
        self.count += 1;
    }
    pub(super) fn percentile(&self, per_mille: u64) -> u64 {
        let rank = (self.count * per_mille).div_ceil(1000);
        let mut seen = 0;
        for (us, count) in self.bins.iter().enumerate() {
            seen += u64::from(*count);
            if seen >= rank {
                return (us.min(40_000) + us.saturating_sub(40_000) * 100) as u64;
            }
        }
        0
    }
}

#[derive(Default)]
pub(super) struct Resources {
    pub peak_rss: u64,
    pub cpu: f64,
    pub peak_cpu: f64,
    #[cfg(target_os = "linux")]
    previous: Option<(std::time::Instant, u64)>,
    #[cfg(target_os = "linux")]
    hz: u64,
}
impl Resources {
    pub(super) fn sample(&mut self) -> ComfortResult<()> {
        #[cfg(not(target_os = "linux"))]
        {
            let output = std::process::Command::new("ps")
                .args(["-o", "rss=,pcpu=", "-p", &std::process::id().to_string()])
                .env("LC_ALL", "C")
                .output()?;
            let invalid = || ComfortError::validation("process RSS/CPU unavailable");
            if !output.status.success() {
                return Err(invalid());
            }
            let mut fields = std::str::from_utf8(&output.stdout)
                .map_err(|_| invalid())?
                .split_whitespace();
            let rss = fields
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|v| *v > 0)
                .ok_or_else(invalid)?;
            self.cpu = fields
                .next()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.)
                .ok_or_else(invalid)?;
            self.peak_cpu = self.peak_cpu.max(self.cpu);
            self.peak_rss = self.peak_rss.max(rss);
        }
        #[cfg(target_os = "linux")]
        {
            let invalid = || ComfortError::validation("invalid Linux process sample");
            if self.hz == 0 {
                let config = std::process::Command::new("getconf")
                    .arg("CLK_TCK")
                    .output()?;
                self.hz = std::str::from_utf8(&config.stdout)
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(invalid)?;
            }
            let stat = std::fs::read_to_string("/proc/self/stat")?;
            // After the last ')' state is field 3, utime/stime are fields 14 and 15.
            let mut fields = stat
                .rsplit_once(')')
                .ok_or_else(invalid)?
                .1
                .split_whitespace()
                .skip(11);
            let mut next = || {
                fields
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(invalid)
            };
            let ticks = next()?.checked_add(next()?).ok_or_else(invalid)?;
            let now = std::time::Instant::now();
            if let Some((time, prior)) = self.previous {
                let dt = now.duration_since(time).as_secs_f64();
                if dt >= 0.5 {
                    let delta = ticks.checked_sub(prior).ok_or_else(invalid)?;
                    self.cpu = 100. * delta as f64 / (dt * self.hz as f64);
                    self.peak_cpu = self.peak_cpu.max(self.cpu);
                    self.previous = Some((now, ticks));
                }
            } else {
                self.previous = Some((now, ticks));
            }
            let status = std::fs::read_to_string("/proc/self/status")?;
            let high = status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))
                .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
                .ok_or_else(invalid)?;
            self.peak_rss = self.peak_rss.max(high);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearest_rank_and_overflow_are_conservative() {
        let mut h = Histogram::default();
        for i in 1..=99 {
            h.record(Duration::from_micros(i));
        }
        h.record(Duration::from_millis(60));
        assert_eq!(h.percentile(990), 99);
        assert_eq!(h.percentile(999), 60_000);
    }
}
