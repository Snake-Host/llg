use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Speederv2Counters {
    pub(crate) upload_before_bytes: u64,
    pub(crate) upload_after_bytes: u64,
    pub(crate) download_before_bytes: u64,
    pub(crate) download_after_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Speederv2Rates {
    pub(crate) upload_before: f64,
    pub(crate) upload_after: f64,
    pub(crate) download_before: f64,
    pub(crate) download_after: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Speederv2Reading {
    pub(crate) rates: Speederv2Rates,
    pub(crate) observed_at: Instant,
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn take_number(input: &str) -> Option<(u64, &str)> {
    let len = input.bytes().take_while(|b| b.is_ascii_digit()).count();
    if len == 0 {
        return None;
    }
    let value = input[..len].parse().ok()?;
    Some((value, &input[len..]))
}

pub(crate) fn parse_report(line: &str) -> Option<Speederv2Counters> {
    let stripped = strip_ansi(line);
    let (_, report) = stripped.split_once("[report]")?;

    let rest = report.strip_prefix("client-->server:(original:")?;
    let (_, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(" pkt;")?;
    let (upload_before_bytes, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(" byte) (fec:")?;
    let (_, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(" pkt,")?;
    let (upload_after_bytes, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(" byte)")?;

    let rest = rest.trim_start_matches(' ');
    let rest = rest.strip_prefix("server-->client:(original:")?;
    let (_, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(" pkt;")?;
    let (download_before_bytes, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(" byte) (fec:")?;
    let (_, rest) = take_number(rest)?;
    let rest = rest
        .strip_prefix(" pkt;")
        .or_else(|| rest.strip_prefix(" pkt,"))?;
    let (download_after_bytes, rest) = take_number(rest)?;
    let _ = rest.strip_prefix(" byte)")?;

    Some(Speederv2Counters {
        upload_before_bytes,
        upload_after_bytes,
        download_before_bytes,
        download_after_bytes,
    })
}

pub(crate) struct Speederv2Meter {
    previous: Option<(Speederv2Counters, Instant)>,
    current: Option<Speederv2Reading>,
}

impl Speederv2Meter {
    pub(crate) fn new() -> Self {
        Self {
            previous: None,
            current: None,
        }
    }

    pub(crate) fn observe(&mut self, counters: Speederv2Counters, now: Instant) {
        let Some((previous, previous_at)) = self.previous else {
            self.previous = Some((counters, now));
            self.current = None;
            return;
        };

        let decreased = counters.upload_before_bytes < previous.upload_before_bytes
            || counters.upload_after_bytes < previous.upload_after_bytes
            || counters.download_before_bytes < previous.download_before_bytes
            || counters.download_after_bytes < previous.download_after_bytes;
        let elapsed = now.saturating_duration_since(previous_at).as_secs_f64();

        if decreased || elapsed <= 0.0 {
            self.previous = Some((counters, now));
            self.current = None;
            return;
        }

        let rates = Speederv2Rates {
            upload_before: (counters.upload_before_bytes - previous.upload_before_bytes) as f64
                / elapsed,
            upload_after: (counters.upload_after_bytes - previous.upload_after_bytes) as f64
                / elapsed,
            download_before: (counters.download_before_bytes - previous.download_before_bytes) as f64
                / elapsed,
            download_after: (counters.download_after_bytes
                - previous.download_after_bytes) as f64
                / elapsed,
        };
        self.previous = Some((counters, now));
        self.current = Some(Speederv2Reading {
            rates,
            observed_at: now,
        });
    }

    pub(crate) fn current(&self) -> Option<Speederv2Reading> {
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn parses_plain_and_colored_report_lines() {
        let line = "2026-12-29 [report]client-->server:(original:10 pkt;1000 byte) (fec:20 pkt,5000 byte)  server-->client:(original:30 pkt;3000 byte) (fec:40 pkt;15000 byte)";
        let expected = Speederv2Counters {
            upload_before_bytes: 1000,
            upload_after_bytes: 5000,
            download_before_bytes: 3000,
            download_after_bytes: 15000,
        };
        assert_eq!(parse_report(line), Some(expected));
        assert_eq!(parse_report(&format!("\x1b[32m{line}\x1b[0m")), Some(expected));
        assert_eq!(parse_report("not a report"), None);
        assert_eq!(parse_report("[report]client-->server:(original:x pkt;1 byte) (fec:1 pkt,1 byte)"), None);
    }

    #[test]
    fn meter_uses_elapsed_time_and_resets_on_counter_decrease() {
        let t0 = Instant::now();
        let mut meter = Speederv2Meter::new();
        let c = |ub: u64, ua: u64, db: u64, da: u64| Speederv2Counters {
            upload_before_bytes: ub, upload_after_bytes: ua,
            download_before_bytes: db, download_after_bytes: da,
        };
        meter.observe(c(0, 0, 0, 0), t0);
        assert!(meter.current().is_none());
        meter.observe(c(1000, 5000, 3000, 15000), t0 + Duration::from_secs(2));
        let reading = meter.current().unwrap();
        assert_eq!(reading.observed_at, t0 + Duration::from_secs(2));
        assert_eq!(reading.rates.upload_before, 500.0);
        assert_eq!(reading.rates.upload_after, 2500.0);
        assert_eq!(reading.rates.download_before, 1500.0);
        assert_eq!(reading.rates.download_after, 7500.0);
        meter.observe(c(10, 10, 10, 10), t0 + Duration::from_secs(3));
        assert!(meter.current().is_none());
        meter.observe(c(1010, 5010, 3010, 15010), t0 + Duration::from_secs(4));
        assert_eq!(meter.current().unwrap().rates.upload_before, 1000.0);
    }
}
