use std::collections::BTreeMap;
use std::io::{self, Write};

use crate::{ChannelInfo, Sample};

/// Formatting options for CSV export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CsvOptions {
    pub separator: char,
    pub decimal_comma: bool,
}

impl CsvOptions {
    /// `,` separated, decimal point. Works everywhere.
    pub const INTERNATIONAL: Self = Self {
        separator: ',',
        decimal_comma: false,
    };
    /// `;` separated, decimal comma. Opens directly in German spreadsheet apps.
    pub const GERMAN: Self = Self {
        separator: ';',
        decimal_comma: true,
    };
}

impl Default for CsvOptions {
    fn default() -> Self {
        Self::INTERNATIONAL
    }
}

/// In-memory recording of one acquisition run.
#[derive(Debug, Clone, Default)]
pub struct Recording {
    channels: Vec<ChannelInfo>,
    series: BTreeMap<u8, Vec<(f64, f64)>>,
}

impl Recording {
    /// Create an empty recording for the given channels (in column order).
    pub fn new(channels: Vec<ChannelInfo>) -> Self {
        let series = channels.iter().map(|c| (c.number, Vec::new())).collect();
        Self { channels, series }
    }

    pub fn channels(&self) -> &[ChannelInfo] {
        &self.channels
    }

    pub fn push(&mut self, s: Sample) {
        if let Some(v) = self.series.get_mut(&s.channel) {
            v.push((s.time, s.value));
        }
    }

    pub fn clear(&mut self) {
        self.series.values_mut().for_each(Vec::clear);
    }

    /// `(time, value)` points of a channel.
    pub fn series(&self, channel: u8) -> &[(f64, f64)] {
        self.series.get(&channel).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn latest(&self, channel: u8) -> Option<(f64, f64)> {
        self.series(channel).last().copied()
    }

    /// Number of rows (longest channel).
    pub fn len(&self) -> usize {
        self.series.values().map(Vec::len).max().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Write a table with one time column and one column per channel.
    /// Rows are aligned by sample index; all channels share one period.
    pub fn write_csv<W: Write>(&self, mut w: W, opt: CsvOptions) -> io::Result<()> {
        let sep = opt.separator;
        let num = |x: f64| {
            let s = format!("{x}");
            if opt.decimal_comma {
                s.replace('.', ",")
            } else {
                s
            }
        };
        let esc = |s: &str| {
            if s.contains(sep) || s.contains('"') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };

        write!(w, "{}", esc("Zeit (s)"))?;
        for c in &self.channels {
            write!(w, "{sep}{}", esc(&c.label()))?;
        }
        writeln!(w)?;

        for row in 0..self.len() {
            let time = self
                .channels
                .iter()
                .find_map(|c| self.series(c.number).get(row).map(|p| p.0))
                .unwrap_or_default();
            // Round to nanoseconds so that `0.1 * 3` is written as `0.3`.
            write!(w, "{}", num((time * 1e9).round() / 1e9))?;
            for c in &self.channels {
                match self.series(c.number).get(row) {
                    Some(&(_, v)) => write!(w, "{sep}{}", num(v))?,
                    None => write!(w, "{sep}")?,
                }
            }
            writeln!(w)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ch(n: u8, name: &str, unit: &str) -> ChannelInfo {
        ChannelInfo {
            number: n,
            name: name.into(),
            unit: unit.into(),
            default_enabled: true,
            min_period: Duration::ZERO,
            typical_period: Duration::from_millis(100),
            exclusive_with: vec![],
            range: None,
            uncertainty: None,
        }
    }

    #[test]
    fn csv_time_without_float_noise() {
        let mut r = Recording::new(vec![ch(1, "Temperatur", "°C")]);
        for i in 0..4u64 {
            r.push(Sample {
                channel: 1,
                index: i,
                time: i as f64 * 0.1,
                value: 20.0,
            });
        }
        let mut out = Vec::new();
        r.write_csv(&mut out, CsvOptions::default()).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\n0.3,20\n"), "{text}");
    }

    #[test]
    fn csv_german() {
        let mut r = Recording::new(vec![ch(1, "Temperatur", "°C"), ch(2, "Druck", "kPa")]);
        r.push(Sample {
            channel: 1,
            index: 0,
            time: 0.0,
            value: 21.5,
        });
        r.push(Sample {
            channel: 2,
            index: 0,
            time: 0.0,
            value: 101.3,
        });
        r.push(Sample {
            channel: 1,
            index: 1,
            time: 0.5,
            value: 21.75,
        });
        let mut out = Vec::new();
        r.write_csv(&mut out, CsvOptions::GERMAN).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert_eq!(
            s,
            "Zeit (s);Temperatur (°C);Druck (kPa)\n0;21,5;101,3\n0,5;21,75;\n"
        );
    }
}
