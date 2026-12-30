//! The §5.4 metrics.

use super::*;

/// Metrics for one replay (§5.4).
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub direct_emitted: usize,
    pub direct_labelled: usize,
    pub direct_true: usize,
    pub direct_found: usize,
    pub false_auto_presents: usize,
    pub compute_us: [u64; 3],
    pub reading_expected: usize,
    pub reading_right: usize,
    pub paraphrase_queries: usize,
    pub paraphrase_r1: usize,
    pub paraphrase_r5: usize,
    pub paraphrase_rr: f64,
    pub switches_expected: usize,
    pub switches_right: usize,
    pub spurious_switches: usize,
    pub peak_buffer_bytes: usize,
    pub end_history: usize,
    pub panics: usize,
}

pub(super) fn ratio(a: usize, b: usize) -> String {
    if b == 0 {
        "n/a".to_owned()
    } else {
        format!("{:.3}", a as f64 / b as f64)
    }
}

impl fmt::Display for Metrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "  direct precision      {} ({}/{})",
            ratio(self.direct_true, self.direct_emitted),
            self.direct_true,
            self.direct_emitted
        )?;
        writeln!(
            f,
            "  direct recall         {} ({}/{})",
            ratio(self.direct_found, self.direct_labelled),
            self.direct_found,
            self.direct_labelled
        )?;
        writeln!(f, "  false Auto presents   {}", self.false_auto_presents)?;
        writeln!(
            f,
            "  detect compute µs     p50 {} · p95 {} · p99 {} (per partial, replay clock)",
            self.compute_us[0], self.compute_us[1], self.compute_us[2]
        )?;
        writeln!(
            f,
            "  reading follow acc.   {} ({}/{})",
            ratio(self.reading_right, self.reading_expected),
            self.reading_right,
            self.reading_expected
        )?;
        let rr = if self.paraphrase_queries == 0 {
            "n/a".to_owned()
        } else {
            format!("{:.3}", self.paraphrase_rr / self.paraphrase_queries as f64)
        };
        writeln!(
            f,
            "  paraphrase R@1/R@5    {} / {} · MRR@10 {} (n={})",
            ratio(self.paraphrase_r1, self.paraphrase_queries),
            ratio(self.paraphrase_r5, self.paraphrase_queries),
            rr,
            self.paraphrase_queries
        )?;
        writeln!(
            f,
            "  voice commands        {} ({}/{})",
            ratio(self.switches_right, self.switches_expected),
            self.switches_right,
            self.switches_expected
        )?;
        writeln!(f, "  spurious switches     {}", self.spurious_switches)?;
        writeln!(
            f,
            "  actor buffers         peak reading {} B · history {} (RSS not measured in-process)",
            self.peak_buffer_bytes, self.end_history
        )?;
        write!(f, "  panics                {}", self.panics)
    }
}
