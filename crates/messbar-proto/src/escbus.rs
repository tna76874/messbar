//! Addressed command protocol of a family of cascadable measuring modules
//! (USB HID, RS-232).
//!
//! Command: `0x1B`, module address, command number, parameters. A `0x1B`
//! after the address is doubled. Answer: result code (`0` = error, nothing
//! follows; otherwise ≥ 1) and values. Numbers are big-endian. The answer
//! carries no length, the host has to know it. Modules that do not exist
//! do not answer.
//!
//! USB reports have a fixed size (8 or 64 bytes). If the first byte is smaller
//! than the report size it is the number of valid bytes that follow,
//! otherwise all bytes are data. RS-232 (38400 baud, 8N1) has no reports.

pub const USB_VID: u16 = 0x0F11;
pub const BAUD: u32 = 38_400;
/// Modules without an answer by then do not exist or are busy.
pub const TIMEOUT_MS: u64 = 100;

const ESC: u8 = 0x1B;
/// Addresses by position in the cascade.
pub const ADDRESSES: [u8; 8] = [0xFF, 0xFE, 0xFC, 0xF8, 0xF0, 0xE0, 0xC0, 0x80];

pub mod cmd {
    pub const GET_HARDWARE: u8 = 1;
    pub const GET_FIRMWARE: u8 = 2;
    pub const READ_USER_DATA: u8 = 6;
    /// Sensor box at input A, input B is the next number.
    pub const GET_SENSOR_BOX: u8 = 16;
    /// Power module only: kind of source (voltage or current).
    pub const GET_CONTROL_MODE: u8 = 16;
    /// Value of input A, input B is the next number.
    pub const GET_INPUT: u8 = 18;
    /// Second generation sensor module, parameter: expected box (4 bytes).
    pub const GET_SENSOR_BOX_2: u8 = 126;
}

/// Address of the serial number for [`cmd::READ_USER_DATA`].
pub const SERIAL_NUMBER: [u8; 2] = [0xFF, 0xFF];

/// USB report size of a supported product, `None` if the device is not
/// supported (no documented protocol).
pub fn report_len(product_id: u16) -> Option<usize> {
    match product_id {
        0x1000 | 0x1020 | 0x1080 | 0x1090 | 0x10A0 | 0x10B0 => Some(8),
        0x1001 | 0x1011 | 0x1021 => Some(64),
        _ => None,
    }
}

pub const USB_PIDS: &[u16] = &[
    0x1000, 0x1001, 0x1011, 0x1020, 0x1021, 0x1080, 0x1090, 0x10A0, 0x10B0,
];

pub fn command(address: u8, command: u8, params: &[u8]) -> Vec<u8> {
    let mut out = vec![ESC, address];
    for &b in [command].iter().chain(params) {
        out.push(b);
        if b == ESC {
            out.push(ESC);
        }
    }
    out
}

/// Split bytes into USB reports of `len` bytes, always with a length byte.
pub fn reports(bytes: &[u8], len: usize) -> Vec<Vec<u8>> {
    bytes
        .chunks(len - 1)
        .map(|c| {
            let mut r = vec![0u8; len];
            r[0] = c.len() as u8;
            r[1..1 + c.len()].copy_from_slice(c);
            r
        })
        .collect()
}

/// Valid bytes of a received USB report.
pub fn report_data(report: &[u8], len: usize) -> &[u8] {
    match report.split_first() {
        Some((&n, rest)) if (n as usize) < len => &rest[..(n as usize).min(rest.len())],
        _ => report,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    Sensor,
    Power,
    Sensor2,
    Display,
    Mobile,
    Pocket2,
    /// Energy and power meter.
    Wattmeter,
    /// Hand-held instruments with sensor inputs.
    Handheld,
    Other(i8),
}

impl Module {
    pub fn from_code(code: u8) -> Self {
        match code as i8 {
            1 => Self::Sensor,
            2 => Self::Power,
            3 => Self::Sensor2,
            11 => Self::Display,
            12 => Self::Mobile,
            29 => Self::Pocket2,
            32 => Self::Wattmeter,
            33..=35 => Self::Handheld,
            other => Self::Other(other),
        }
    }

    /// Neutral name for lists.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sensor | Self::Sensor2 => "Messmodul",
            Self::Power => "Leistungsmodul",
            Self::Display => "Anzeigemodul",
            Self::Mobile => "Mobiles Messgerät",
            Self::Pocket2 => "Taschen-Messmodul",
            Self::Wattmeter => "Energie- und Leistungsmesser",
            Self::Handheld => "Universelles Messinstrument",
            Self::Other(_) => "Unbekanntes Modul",
        }
    }
}

/// Measuring range: code and value of 2000 digits.
pub type Range = (u8, f64);

/// Digits at the nominal end of a range.
const FULL_SCALE: f64 = 2000.0;

/// Ranges of an input, largest first.
pub mod ranges {
    use super::Range;

    pub const VOLTAGE: &[Range] = &[
        (136, 100.0),
        (168, 30.0),
        (200, 10.0),
        (232, 3.0),
        (192, 1.0),
        (224, 0.3),
    ];
    /// Second generation. The largest range is nominally ±250 V but scaled to 610 V.
    pub const VOLTAGE_2: &[Range] = &[
        (137, 610.0),
        (136, 100.0),
        (168, 30.0),
        (200, 10.0),
        (232, 3.0),
        (192, 1.0),
        (224, 0.3),
        (143, 0.1),
    ];
    pub const CURRENT: &[Range] = &[(144, 3.0), (176, 1.0), (208, 0.3), (240, 0.1)];
    pub const CURRENT_2: &[Range] = &[(144, 3.0), (176, 1.0), (208, 0.3), (240, 0.1), (151, 0.03)];
    /// Sensor socket, sensor box in its first range.
    pub const SENSOR: &[Range] = &[
        (8, 1.0),
        (40, 0.3),
        (72, 0.1),
        (104, 0.03),
        (64, 0.01),
        (96, 0.003),
    ];
    pub const POWER_VOLTAGE: &[Range] = &[(72, 10.0)];
    pub const POWER_CURRENT: &[Range] = &[(176, 1.0), (208, 0.3), (240, 0.1)];
    pub const POWER_CURRENT_SOURCE: &[Range] = &[(176, 1.0)];
    pub const POWER_VOLTAGE_MEASURED: &[Range] = &[(72, 10.0), (104, 3.0), (64, 1.0)];
    /// The largest range is nominally ±250 V but scaled to 500 V.
    pub const WATTMETER_VOLTAGE: &[Range] = &[
        (0, 500.0),
        (1, 50.0),
        (2, 5.0),
        (4, 0.5),
        (5, 0.05),
        (6, 0.005),
    ];
    /// The largest range is nominally ±10 A but scaled to 20 A.
    pub const WATTMETER_CURRENT: &[Range] = &[
        (0, 20.0),
        (1, 2.0),
        (2, 0.2),
        (4, 0.02),
        (5, 0.002),
        (6, 0.000_2),
    ];
}

/// Answer to [`cmd::GET_INPUT`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub digits: i16,
    /// The value lies outside the range.
    pub overflow: bool,
}

pub const INPUT_ANSWER_LEN: usize = 3;

pub fn parse_input(answer: &[u8]) -> Option<Reading> {
    match *answer {
        [code @ 1..=3, hi, lo] => Some(Reading {
            digits: i16::from_be_bytes([hi, lo]),
            overflow: code != 1,
        }),
        _ => None,
    }
}

/// Picks the measuring range from the previous readings.
#[derive(Debug, Clone)]
pub struct AutoRange {
    ranges: &'static [Range],
    at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outcome {
    Value(f64),
    /// Repeat with the new [`AutoRange::code`].
    Again,
    /// Larger than the largest range.
    OutOfRange,
}

impl AutoRange {
    /// Starts with the largest range, which is the safe one.
    pub fn new(ranges: &'static [Range]) -> Self {
        Self { ranges, at: 0 }
    }

    pub fn code(&self) -> u8 {
        self.ranges[self.at].0
    }

    pub fn evaluate(&mut self, r: Reading) -> Outcome {
        let scale = self.ranges[self.at].1;
        if r.overflow {
            if self.at == 0 {
                return Outcome::OutOfRange;
            }
            self.at -= 1;
            return Outcome::Again;
        }
        let value = r.digits as f64 / FULL_SCALE * scale;
        // Change down only if the value fits well, otherwise it would flutter.
        if let Some(&(_, next)) = self.ranges.get(self.at + 1) {
            if value.abs() < 0.8 * next {
                self.at += 1;
                return Outcome::Again;
            }
        }
        Outcome::Value(value)
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_is_doubled_as_in_the_specification() {
        // Set display time to 14:00:00, 27 June 1999.
        let c = command(0xFF, 0x0B, &[14, 0, 0, 27, 6, 7, 0xCF]);
        assert_eq!(
            c,
            [0x1B, 0xFF, 0x0B, 0x0E, 0, 0, 0x1B, 0x1B, 0x06, 0x07, 0xCF]
        );
    }

    #[test]
    fn report_framing() {
        assert_eq!(
            reports(&command(0xFF, 1, &[]), 8),
            [[3, 0x1B, 0xFF, 1, 0, 0, 0, 0]]
        );
        assert_eq!(reports(&[9; 11], 8).len(), 2);
        assert_eq!(report_data(&[3, 1, 1, 3, 9, 9, 9, 9], 8), [1, 1, 3]);
        let full = [0x1B, 0xFF, 0x29, 0, 0, 0, 1, 0];
        assert_eq!(report_data(&full, 8), full);
        // 27 is a length in a 64 byte report.
        assert_eq!(report_data(&[0x1B; 64], 64).len(), 27);
        assert!(report_data(&[], 8).is_empty());
    }

    #[test]
    fn range_follows_the_value() {
        let ok = |digits| Reading {
            digits,
            overflow: false,
        };
        let mut a = AutoRange::new(ranges::VOLTAGE);
        assert_eq!(a.evaluate(ok(100)), Outcome::Again); // 5 V in ±100 V
        assert_eq!(a.evaluate(ok(333)), Outcome::Again); // in ±30 V
        assert_eq!((a.code(), a.evaluate(ok(1000))), (200, Outcome::Value(5.0)));
        let over = Reading {
            digits: 2047,
            overflow: true,
        };
        assert_eq!(a.evaluate(over), Outcome::Again);
        assert_eq!(a.code(), 168);
        assert_eq!(a.evaluate(over), Outcome::Again);
        assert_eq!(a.evaluate(over), Outcome::OutOfRange);
    }

    #[test]
    fn readings() {
        let r = parse_input(&[1, 0xFC, 0x18]).unwrap();
        assert_eq!((r.digits, r.overflow), (-1000, false));
        assert!(parse_input(&[3, 0, 0]).unwrap().overflow);
        assert_eq!(parse_input(&[0]), None);
    }
}
