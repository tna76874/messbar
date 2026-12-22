//! Text protocol of the oldest multi-channel interface (four analog and two
//! ultrasonic/digital inputs), identical over USB bulk and RS-232.
//!
//! Commands are lists `s{command,parameter,…}` ended by a carriage return.
//! Answers are lists `{ +1.00000E+00, … }` or strings `"NAME "`. In real-time
//! mode every sample arrives as `{ channel values…, seconds since the
//! previous sample }`, channels in ascending order. USB pads every transfer
//! to 64 bytes; [`Reassembler`] ignores anything outside lists and strings.
//!
//! RS-232: 38400 baud, 8N1. The first byte is lost while the interface
//! sleeps, hence [`WAKE`].

pub const USB_PID: u16 = 0x0001;
pub const BAUD: u32 = 38_400;

/// Wakes a sleeping interface, ignored otherwise.
pub const WAKE: &str = "s\r";
/// Clears channels, data and errors.
pub const RESET: &str = "s{0}\r";
/// Clears all channel assignments.
pub const CLEAR_CHANNELS: &str = "s{1,0}\r";
pub const ABORT: &str = "s{6,0}\r";
/// Answered by a list of [`STATUS_LEN`] values.
pub const REQUEST_STATUS: &str = "s{7}\r";

pub const STATUS_LEN: usize = 17;
pub const SETUP_LEN: usize = 15;
/// Constant at index 3 of the status, marks it as valid.
const STATUS_MARK: f64 = 8888.0;

/// What a channel measures (parameter of command 1).
pub mod operation {
    /// Identify the sensor and use its calibration (0–5 V if there is none).
    pub const AUTO: u8 = 1;
    /// ±10 V input. For ultrasonic channels: distance in metres.
    pub const TEN_VOLT: u8 = 2;
    pub const METRES: u8 = 2;
}

pub fn setup_channel(channel: u8, operation: u8) -> String {
    format!("s{{1,{channel},{operation}}}\r")
}

/// Answered by a string.
pub fn request_name(channel: u8) -> String {
    format!("s{{116,{channel}}}\r")
}

/// Answered by a list of [`SETUP_LEN`] values.
pub fn request_setup(channel: u8) -> String {
    format!("s{{115,{channel}}}\r")
}

/// Real-time measurement until [`ABORT`]. The period is a multiple of 100 µs.
pub fn start_realtime(period_s: f64) -> String {
    format!("s{{3,{:.4},-1,0}}\r", period_s)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    List(Vec<f64>),
    Text(String),
}

/// Extracts lists and strings from the byte stream.
#[derive(Debug, Default)]
pub struct Reassembler {
    /// Closing delimiter and content of the item being received.
    open: Option<(u8, String)>,
}

impl Reassembler {
    /// Longest answer: 32 numbers of 14 characters.
    const MAX: usize = 1024;

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Reply> {
        let mut out = Vec::new();
        for &b in bytes {
            match (&mut self.open, b) {
                // A new list always starts over: the end of the previous one was lost.
                (_, b'{') => self.open = Some((b'}', String::new())),
                (None, b'"') => self.open = Some((b'"', String::new())),
                (None, _) => {}
                (Some((end, _)), b) if *end == b => {
                    let (end, text) = self.open.take().expect("matched above");
                    if end == b'"' {
                        out.push(Reply::Text(text.trim().to_string()));
                    } else if let Some(v) = numbers(&text) {
                        out.push(Reply::List(v));
                    }
                }
                (Some((_, text)), b) => {
                    if b.is_ascii_graphic() || b == b' ' {
                        text.push(b as char);
                    }
                    if text.len() > Self::MAX {
                        self.open = None;
                    }
                }
            }
        }
        out
    }
}

fn numbers(text: &str) -> Option<Vec<f64>> {
    text.split(',').map(|n| n.trim().parse().ok()).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub firmware: String,
    /// Error of a previous command, 0 = none.
    pub error: u16,
}

pub fn parse_status(list: &[f64]) -> Option<Status> {
    (list.len() == STATUS_LEN && list[3] == STATUS_MARK).then(|| Status {
        firmware: format!("{:.5}", list[0]),
        error: list[1] as u16,
    })
}

/// Properties the interface reports for an identified sensor.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub range: Option<(f64, f64)>,
    pub typical_period_s: f64,
}

pub fn parse_setup(list: &[f64]) -> Option<Setup> {
    (list.len() == SETUP_LEN).then(|| Setup {
        range: (list[2] < list[3]).then_some((list[2], list[3])),
        typical_period_s: list[5],
    })
}

/// `BAROMETER(KPA)` → `("Barometer", "kPa")`. Units not in brackets stay
/// part of the name.
pub fn split_name(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let (name, unit) = match raw.rfind('(') {
        Some(i) if raw.ends_with(')') => (&raw[..i], crate::sensor::clean_unit(&raw[i..])),
        _ => (raw, String::new()),
    };
    let name = name.trim();
    let name = if name.len() > 3 && !name.chars().any(|c| c.is_lowercase()) {
        // Names are all upper case; short ones (PH, EKG) are abbreviations.
        name[..1].to_string() + &name[1..].to_lowercase()
    } else {
        name.to_string()
    };
    (name, unit)
}

/// Text for an error code of the status list.
pub fn error_text(code: u16) -> &'static str {
    match code {
        5 | 6 | 8 | 9 | 40 => "Befehl nicht verstanden",
        12 | 13 | 18 => "Kanal lässt sich so nicht einstellen",
        31 => "kein Kanal eingerichtet",
        32 => "Messintervall ungültig",
        33 => "Anzahl der Messwerte ungültig",
        _ => "Fehler im Interface",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(setup_channel(3, operation::AUTO), "s{1,3,1}\r");
        assert_eq!(start_realtime(0.1), "s{3,0.1000,-1,0}\r");
    }

    #[test]
    fn status_as_in_the_manual() {
        let text = "{ +6.01120E+00, +3.10000E+01, +0.00000E+00, +8.88800E+03,\r\n\
            +1.00000E+01, +0.00000E+00, +0.00000E+00, +0.00000E+00, +0.00000E+00,\r\n\
            +6.10000E+01, +2.00000E+00, +0.00000E+00, +0.00000E+00, +1.00000E+00,\r\n\
            +0.00000E+00, +0.00000E+00, +0.00000E+00}\r\n";
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize(bytes.len().next_multiple_of(64), 0); // USB padding
        let mut r = Reassembler::default();
        let mut replies = Vec::new();
        for chunk in bytes.chunks(64) {
            replies.extend(r.push(chunk));
        }
        let [Reply::List(l)] = &replies[..] else {
            panic!("{replies:?}")
        };
        let s = parse_status(l).unwrap();
        assert_eq!((s.firmware.as_str(), s.error), ("6.01120", 31));
    }

    #[test]
    fn strings_and_samples_in_one_chunk() {
        let mut r = Reassembler::default();
        assert_eq!(
            r.push(b"\"BAROMETER(KPA) \"\r\n{ +2.5E+00, +1.0E-01 }\r\n{ +2."),
            [
                Reply::Text("BAROMETER(KPA)".into()),
                Reply::List(vec![2.5, 0.1])
            ]
        );
        // The rest of a broken list is dropped, the next one is complete.
        assert_eq!(r.push(b"{ +1 }"), [Reply::List(vec![1.0])]);
        assert_eq!(r.push(b"{ x }"), []);
    }

    #[test]
    fn names() {
        assert_eq!(
            split_name("BAROMETER(KPA) "),
            ("Barometer".into(), "kPa".into())
        );
        assert_eq!(split_name("PH "), ("PH".into(), "".into()));
        assert_eq!(
            split_name("VOLTAGE 0 TO 5(V)"),
            ("Voltage 0 to 5".into(), "V".into())
        );
    }
}
