//! A measurement across stations, as every member sees it.
//!
//! Each station records the values of its own device. The common recording is
//! put together from these on every station separately, so none is in charge.
//! All sources measure with the same period; what a source measured before the
//! last one was ready is left out. Row `n` therefore means the same moment for
//! all channels, to within half a period.

use std::collections::BTreeMap;

use messbar_core::{ChannelInfo, Recording, Sample};
use serde::{Deserialize, Serialize};

/// One device taking part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub station: String,
    /// Name of the station, for the channel names.
    pub name: String,
    pub channels: Vec<ChannelInfo>,
    /// Number of values before the common start.
    pub skip: u64,
}

/// Description of a measurement, the same on all stations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunInfo {
    pub id: String,
    /// Higher than that of all earlier measurements.
    pub seq: u64,
    /// Seconds.
    pub period: f64,
    pub sources: Vec<Source>,
    pub stopped: bool,
}

/// `(channel, index, time, value)` as in [`crate::station::Event::Samples`].
pub type Row = (u8, u64, f64, f64);

struct State {
    ended: bool,
    /// The source confirmed that it is measuring.
    seen: bool,
    /// Values received per channel of the device.
    got: BTreeMap<u8, u64>,
    /// Channel number of the device → number in the common recording.
    numbers: BTreeMap<u8, u8>,
}

pub struct View {
    pub info: RunInfo,
    pub recording: Recording,
    states: Vec<State>,
}

/// Name of a channel when several devices are shown together.
pub fn channel_name(name: &str, station: &str, several: bool) -> String {
    if several {
        format!("{name} · {station}")
    } else {
        name.into()
    }
}

/// Values the sources measured before the last one started, by the delay of
/// each start (seconds after the agreed moment).
pub fn skips(delays: &[f64], period: f64) -> Vec<u64> {
    let last = delays.iter().copied().fold(0.0, f64::max);
    delays
        .iter()
        .map(|d| ((last - d) / period).round().max(0.0) as u64)
        .collect()
}

impl View {
    /// `number`: common number for a channel of a station, `None` if there is
    /// none left.
    pub fn new(info: RunInfo, mut number: impl FnMut(&str, u8) -> Option<u8>) -> Self {
        let several = info.sources.len() > 1;
        let mut channels = Vec::new();
        let mut states = Vec::new();
        for s in &info.sources {
            let mut numbers = BTreeMap::new();
            for c in &s.channels {
                let Some(n) = number(&s.station, c.number) else {
                    continue;
                };
                numbers.insert(c.number, n);
                channels.push(ChannelInfo {
                    number: n,
                    name: channel_name(&c.name, &s.name, several),
                    exclusive_with: Vec::new(),
                    ..c.clone()
                });
            }
            states.push(State {
                ended: false,
                seen: false,
                got: s.channels.iter().map(|c| (c.number, 0)).collect(),
                numbers,
            });
        }
        Self {
            info,
            recording: Recording::new(channels),
            states,
        }
    }

    fn state(&mut self, station: &str) -> Option<(&Source, &mut State)> {
        let i = self
            .info
            .sources
            .iter()
            .position(|s| s.station == station)?;
        Some((&self.info.sources[i], &mut self.states[i]))
    }

    pub fn has_source(&self, station: &str) -> bool {
        self.info.sources.iter().any(|s| s.station == station)
    }

    pub fn running(&self) -> bool {
        !self.info.stopped && self.states.iter().any(|s| !s.ended)
    }

    /// Values received so far per channel of the device.
    pub fn have(&self, station: &str) -> Vec<(u8, u64)> {
        self.info
            .sources
            .iter()
            .position(|s| s.station == station)
            .map(|i| self.states[i].got.iter().map(|(c, n)| (*c, *n)).collect())
            .unwrap_or_default()
    }

    /// Add values of a source, numbered from `from`. Returns the new rows.
    pub fn add(&mut self, station: &str, channel: u8, from: u64, values: &[f64]) -> Vec<Row> {
        let period = self.info.period;
        let Some((source, state)) = self.state(station) else {
            return Vec::new();
        };
        let skip = source.skip;
        let Some(got) = state.got.get_mut(&channel) else {
            return Vec::new();
        };
        // Known values may come again, but there must be no gap.
        if from > *got {
            return Vec::new();
        }
        let known = (*got - from) as usize;
        let Some(new) = values.get(known..).filter(|v| !v.is_empty()) else {
            return Vec::new();
        };
        let first = *got;
        *got += new.len() as u64;
        let Some(&number) = state.numbers.get(&channel) else {
            return Vec::new();
        };
        let rows: Vec<Row> = (first..)
            .zip(new)
            .filter(|(i, _)| *i >= skip)
            .map(|(i, v)| (number, i - skip, (i - skip) as f64 * period, *v))
            .collect();
        for &(channel, index, time, value) in &rows {
            self.recording.push(Sample {
                channel,
                index,
                time,
                value,
            });
        }
        rows
    }

    /// What a source says about itself: the last measurement it took part in
    /// and whether it still runs. `fresh`: first message of a connection.
    /// Returns whether [`Self::running`] changed.
    pub fn report(&mut self, station: &str, run: Option<&str>, running: bool, fresh: bool) -> bool {
        let before = self.running();
        let id = self.info.id.clone();
        if let Some((_, s)) = self.state(station) {
            if run == Some(id.as_str()) {
                s.seen = true;
                s.ended = !running;
            } else if s.seen || fresh {
                // Busy with something else, or restarted.
                s.ended = true;
            }
            // Otherwise the message is older than the start.
        }
        before != self.running()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn info() -> RunInfo {
        let ch = |number| ChannelInfo {
            number,
            name: "Temperatur".into(),
            unit: "°C".into(),
            default_enabled: true,
            min_period: Duration::ZERO,
            typical_period: Duration::ZERO,
            exclusive_with: vec![2],
            range: None,
            uncertainty: None,
        };
        let source = |station: &str, skip| Source {
            station: station.into(),
            name: station.to_uppercase(),
            channels: vec![ch(1)],
            skip,
        };
        RunInfo {
            id: "r".into(),
            seq: 1,
            period: 0.5,
            sources: vec![source("a", 2), source("b", 0)],
            stopped: false,
        }
    }

    fn view() -> View {
        View::new(info(), |s, c| Some(if s == "a" { c } else { 100 }))
    }

    #[test]
    fn earlier_values_are_left_out() {
        assert_eq!(skips(&[0.02, 1.04, 0.0], 0.5), [2, 0, 2]);
        assert_eq!(skips(&[0.01, 0.0], 0.5), [0, 0]);
        let mut v = view();
        let names: Vec<_> = v.recording.channels().iter().map(|c| c.label()).collect();
        assert_eq!(names, ["Temperatur · A (°C)", "Temperatur · B (°C)"]);
        assert_eq!(v.add("a", 1, 0, &[1.0, 2.0, 3.0]), [(1, 0, 0.0, 3.0)]);
        assert_eq!(v.add("b", 1, 0, &[9.0]), [(100, 0, 0.0, 9.0)]);
    }

    #[test]
    fn repeated_values_and_gaps() {
        let mut v = view();
        assert_eq!(v.add("b", 1, 0, &[1.0, 2.0]).len(), 2);
        assert_eq!(v.add("b", 1, 1, &[2.0, 3.0]), [(100, 2, 1.0, 3.0)]);
        assert!(v.add("b", 1, 0, &[1.0, 2.0]).is_empty());
        assert!(v.add("b", 1, 7, &[8.0]).is_empty(), "Lücke");
        assert_eq!(v.have("b"), [(1, 3)]);
        assert!(v.add("fremd", 1, 0, &[1.0]).is_empty());
        assert!(v.add("b", 5, 0, &[1.0]).is_empty());
    }

    #[test]
    fn ends_with_the_last_source() {
        let mut v = view();
        assert!(
            !v.report("a", Some("alt"), false, false),
            "von vor dem Start"
        );
        assert!(v.running());
        v.report("a", Some("r"), true, false);
        assert!(!v.report("a", Some("r"), false, false));
        assert!(v.running(), "b misst weiter");
        assert!(v.report("b", None, false, true), "b wurde neu gestartet");
        assert!(!v.running());
    }
}
