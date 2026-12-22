//! Analog sensors: identification, sensor memory and calibration.
//!
//! A sensor plugged into an analog interface identifies itself by a number:
//!
//! * `0` – no identification (or nothing plugged in): only the voltage is known,
//! * `1…19` – identified by a resistor: data comes from the [`builtin`] table,
//! * `20…` – the sensor has a 128 byte memory with name, range and up to
//!   three calibrations ([`SensorRecord::parse`]).

use crate::{err, skip8, DecodeError, Reader};

/// First identification number of sensors with their own memory.
pub const FIRST_WITH_MEMORY: u32 = 20;
/// Size of the sensor memory record.
pub const RECORD_LEN: usize = 128;

/// Thermistor sensors form a voltage divider with this resistor …
const DIVIDER_OHM: f64 = 15_000.0;
/// … at this supply voltage.
const DIVIDER_VOLT: f64 = 5.0;

/// One calibration: coefficients and the unit of the result.
#[derive(Debug, Clone, PartialEq)]
pub struct Calibration {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub unit: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SensorRecord {
    pub number: u8,
    pub serial: Option<u32>,
    pub name: String,
    /// Uses the ±10 V input instead of 0–5 V.
    pub ten_volt: bool,
    pub min_period_s: f64,
    pub typical_period_s: f64,
    pub range: Option<(f64, f64)>,
    equation: u8,
    pub calibration: Calibration,
}

/// `(C)` → `°C`, `(PCT)` → `%`, …; brackets and padding removed.
pub fn clean_unit(raw: &str) -> String {
    let u = raw
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim();
    match u {
        "C" | "c" => "°C",
        "F" => "°F",
        "PCT" => "%",
        "PPM" => "ppm",
        "v" => "V",
        "KPA" => "kPa",
        "Volts" => "V",
        other => other,
    }
    .to_string()
}

fn xor_checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |a, b| a ^ b)
}

impl SensorRecord {
    /// Decode the sensor memory. All numbers are little-endian.
    pub fn parse(p: &[u8]) -> Result<Self, DecodeError> {
        if p.len() < RECORD_LEN {
            return err(format!("Sensorspeicher zu kurz ({} Bytes)", p.len()));
        }
        let p = &p[..RECORD_LEN];
        if p.iter().all(|&b| b == p[0]) {
            return err("Sensorspeicher ist leer");
        }
        // Besides the plain checksum, sensors in the field carry it inverted
        // or with the bit order reversed. Some have none but a valid date.
        let sum = xor_checksum(&p[..127]);
        let bcd = |b: u8, max: u8| b >> 4 <= max && b & 15 <= 9;
        if ![sum, !sum, sum.reverse_bits()].contains(&p[127]) && !(bcd(p[5], 9) && bcd(p[6], 5)) {
            return err("Prüfsumme des Sensorspeichers falsch");
        }
        let r = Reader(p);
        let (highest, active) = (r.u8(68)?, r.u8(69)?);
        if highest > 2 || active > highest {
            return err("ungültige Kalibrierseite im Sensorspeicher");
        }
        let at = 70 + 19 * active as usize;
        let calibration = Calibration {
            a: r.f32(at)? as f64,
            b: r.f32(at + 4)? as f64,
            c: r.f32(at + 8)? as f64,
            unit: clean_unit(&r.cstr(at + 12, 7)?),
        };
        if ![calibration.a, calibration.b, calibration.c]
            .iter()
            .all(|v| v.is_finite())
        {
            return err("ungültige Kalibrierung im Sensorspeicher");
        }
        let (min, max) = (r.f32(59)? as f64, r.f32(63)? as f64);
        let serial = u32::from_le_bytes([p[2], p[3], p[4], 0]);
        let short = r.cstr(28, 12)?;
        let long = r.cstr(8, 20)?;
        Ok(Self {
            number: p[1],
            serial: (serial != 0 && serial != 0xff_ffff).then_some(serial),
            name: if long.is_empty() { short } else { long },
            ten_volt: p[57] == 2,
            min_period_s: r.f32(44)? as f64,
            typical_period_s: r.f32(48)? as f64,
            range: (min.is_finite() && max.is_finite() && min < max).then_some((min, max)),
            equation: p[58],
            calibration,
        })
    }

    /// Whether the calibration equation is one we can evaluate. Otherwise
    /// [`Self::convert`] would have to return bare volts under a wrong unit.
    pub fn is_supported(&self) -> bool {
        (1..=12).contains(&self.equation)
    }

    /// Volts → measured quantity.
    pub fn convert(&self, volts: f64) -> f64 {
        let Calibration { a, b, c, ref unit } = self.calibration;
        let x = volts;
        match self.equation {
            1 => a + b * x,
            2 => a + b * x + c * x * x,
            3 => a * x.powf(b),
            4 => a * b.powf(x),
            5 => a + b * x.ln(),
            6 => a + b * (1.0 / x).ln(),
            7 => a * (b * x).exp(),
            8 => a * (b / x).exp(),
            9 => a * x.powf(b * x),
            10 => a * x.powf(b / x),
            11 => 1.0 / (a + b * (c * x).ln()),
            12 => {
                let v = x.clamp(0.001 * DIVIDER_VOLT, 0.999 * DIVIDER_VOLT);
                let ln = (v * DIVIDER_OHM / (DIVIDER_VOLT - v)).ln();
                let kelvin = 1.0 / (a + b * ln + c * ln.powi(3));
                match unit.as_str() {
                    "°C" => kelvin - 273.15,
                    "°F" => (kelvin - 273.15) * 1.8 + 32.0,
                    _ => kelvin,
                }
            }
            _ => x,
        }
    }
}

/// Sensors without memory, identified by a resistor.
pub fn builtin(number: u32) -> Option<SensorRecord> {
    // name, ±10 V input, min/typical period, range, equation, a, b, c, unit
    type Row = (
        &'static str,
        bool,
        f64,
        f64,
        (f64, f64),
        u8,
        [f64; 3],
        &'static str,
    );
    const FAST: f64 = 0.000_02;
    #[rustfmt::skip]
    let row: Row = match number {
        1 => ("Thermoelement", false, 0.005, 0.5, (-200.0, 1400.0), 1, [-27.6, 552.6, 0.0], "°C"),
        2 => ("Spannung ±10 V", true, FAST, 0.1, (-10.0, 10.0), 1, [0.0, 1.0, 0.0], "V"),
        3 => ("Stromstärke ±10 A", false, FAST, 0.1, (-10.0, 10.0), 1, [0.0, 1.0, 0.0], "A"),
        8 => ("Differenzspannung", false, FAST, 0.1, (-6.6, 6.6), 1, [6.25, -2.5, 0.0], "V"),
        9 => ("Stromstärke", false, FAST, 0.1, (-0.6, 0.6), 1, [0.625, -0.25, 0.0], "A"),
        10 => ("Temperatur", false, 0.5, 0.5, (-20.0, 125.0), 12, [1.02119e-3, 2.22468e-4, 1.33342e-7], "°C"),
        11 => ("Spannung ±30 V", true, FAST, 0.1, (-30.0, 30.0), 1, [0.0, 3.0, 0.0], "V"),
        12 => ("Licht", false, 0.001, 0.05, (0.0, 1.0), 1, [0.0006, 0.2, 0.0], ""),
        13 => ("Herzfrequenz-Signal", false, 0.01, 0.02, (0.0, 3.0), 1, [0.0, 1.0, 0.0], "V"),
        14 => ("Spannung 0…5 V", false, FAST, 0.1, (0.0, 5.0), 1, [0.0, 1.0, 0.0], "V"),
        15 => ("EKG", false, 0.005, 0.01, (-0.5, 4.0), 1, [0.0, 1.0, 0.0], "mV"),
        16 => ("Temperatur (lang)", false, 0.01, 0.5, (-50.0, 150.0), 1, [-53.073, 58.341, 0.0], "°C"),
        17 => ("CO₂-Gas", false, 4.0, 4.0, (0.0, 5000.0), 1, [0.0, 2000.0, 0.0], "ppm"),
        18 => ("Sauerstoff-Gas", false, 1.0, 1.0, (0.0, 27.0), 1, [0.0, 6.769, 0.0], "%"),
        _ => return None,
    };
    let (name, ten_volt, min_period_s, typical_period_s, range, equation, [a, b, c], unit) = row;
    Some(SensorRecord {
        number: number as u8,
        serial: None,
        name: name.into(),
        ten_volt,
        min_period_s,
        typical_period_s,
        range: Some(range),
        equation,
        calibration: Calibration {
            a,
            b,
            c,
            unit: unit.into(),
        },
    })
}

/// Factory calibration of the analog interface's converter, stored
/// big-endian in the interface itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactoryCalibration {
    /// `(offset, slope)` of the ±10 V input.
    high: (i16, f32),
    /// `(offset, slope)` of the 0–5 V input.
    low: (i16, f32),
}

impl FactoryCalibration {
    pub const LEN: usize = 20;
    const SIGNATURE: u8 = 0x9C;

    /// `None` if the memory holds no (plausible) calibration.
    pub fn parse(p: &[u8]) -> Option<Self> {
        if p.len() < Self::LEN || p[1] != Self::SIGNATURE {
            return None;
        }
        let i = |at: usize| i16::from_be_bytes([p[at], p[at + 1]]);
        let f = |at: usize| f32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
        let cal = Self {
            high: (i(4), f(8)),
            low: (i(6), f(12)),
        };
        let plausible = |s: f32| (0.5..2.0).contains(&s);
        (plausible(cal.high.1) && plausible(cal.low.1)).then_some(cal)
    }
}

/// Channel numbers of the analog interface.
pub mod channel {
    /// Bare voltage, 0–5 V input.
    pub const LOW: u8 = 1;
    /// Bare voltage, ±10 V input.
    pub const HIGH: u8 = 2;
    /// The identified sensor in its own unit.
    pub const SENSOR: u8 = 3;
}

/// Everything needed to turn raw values of the analog interface into numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Analog {
    pub factory: Option<FactoryCalibration>,
    pub sensor: Option<SensorRecord>,
}

impl Analog {
    /// Converter input to select for a channel.
    pub fn input(&self, channel: u8) -> u8 {
        let high = match channel {
            channel::HIGH => true,
            channel::SENSOR => self.sensor.as_ref().is_some_and(|s| s.ten_volt),
            _ => false,
        };
        if high {
            skip8::input::VIN
        } else {
            skip8::input::VIN_LOW
        }
    }

    /// Raw converter value → value of the channel.
    pub fn convert(&self, channel: u8, raw: i16) -> f64 {
        let input = self.input(channel);
        let raw = match self.factory {
            Some(f) => {
                let (offset, slope) = if input == skip8::input::VIN {
                    f.high
                } else {
                    f.low
                };
                ((raw as f64 + offset as f64) * slope as f64 + 0.5).floor()
            }
            None => raw as f64,
        };
        let volts = skip8::analog_volts(raw, input);
        match (&self.sensor, channel) {
            (Some(s), channel::SENSOR) => s.convert(volts),
            _ => volts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Record as stored in a pressure sensor (values from public examples).
    pub(crate) fn record() -> Vec<u8> {
        let mut p = vec![0u8; RECORD_LEN];
        p[0] = 1;
        p[1] = 24;
        p[2..5].copy_from_slice(&[0x39, 0x30, 0]);
        p[8..17].copy_from_slice(b"Barometer");
        p[28..32].copy_from_slice(b"Baro");
        p[44..48].copy_from_slice(&0.01f32.to_le_bytes());
        p[48..52].copy_from_slice(&0.5f32.to_le_bytes());
        p[57] = 14;
        p[58] = 1;
        p[59..63].copy_from_slice(&80.0f32.to_le_bytes());
        p[63..67].copy_from_slice(&110.0f32.to_le_bytes());
        p[68] = 1;
        p[69] = 1;
        // page 1 is active
        p[89..93].copy_from_slice(&81.952f32.to_le_bytes());
        p[93..97].copy_from_slice(&7.8f32.to_le_bytes());
        p[101..106].copy_from_slice(b"(kPa)");
        p[127] = xor_checksum(&p[..127]);
        p
    }

    #[test]
    fn parses_sensor_memory() {
        let s = SensorRecord::parse(&record()).unwrap();
        assert_eq!((s.number, s.serial), (24, Some(12345)));
        assert_eq!((s.name.as_str(), s.ten_volt), ("Barometer", false));
        assert_eq!(s.calibration.unit, "kPa");
        assert_eq!(s.range, Some((80.0, 110.0)));
        assert!((s.convert(2.0) - 97.552).abs() < 1e-4);
    }

    #[test]
    fn accepts_checksum_variants_and_rejects_garbage() {
        let good = record();
        for f in [|c: u8| !c, u8::reverse_bits] {
            let mut p = good.clone();
            p[5] = 0xff; // no valid date, so the checksum decides
            p[127] = f(xor_checksum(&p[..127]));
            SensorRecord::parse(&p).unwrap();
        }
        let mut bad = good.clone();
        bad[5] = 0xff;
        bad[127] = xor_checksum(&bad[..127]) ^ 0x01;
        assert!(SensorRecord::parse(&bad).is_err());
        assert!(SensorRecord::parse(&[0xff; RECORD_LEN]).is_err());
        assert!(SensorRecord::parse(&good[..100]).is_err());
        let mut page = good;
        page[69] = 2;
        assert!(SensorRecord::parse(&page).is_err());
    }

    #[test]
    fn thermistor_equation() {
        // 20 kΩ thermistor: 25 °C at 20 kΩ, i.e. 5 V · 20/(20+15).
        let t = builtin(10).unwrap();
        assert!((t.convert(5.0 * 20.0 / 35.0) - 25.0).abs() < 0.1);
        assert!(t.convert(0.0).is_finite() && t.convert(5.0).is_finite());
    }

    #[test]
    fn builtin_sensors() {
        assert!(builtin(0).is_none() && builtin(4).is_none() && builtin(20).is_none());
        // Centre-zero probe: 2.5 V means 0.
        assert_eq!(builtin(8).unwrap().convert(2.5), 0.0);
        for s in (0..20).filter_map(builtin) {
            assert!(s.is_supported(), "{}", s.name);
        }
    }

    #[test]
    fn factory_calibration_is_big_endian_and_optional() {
        let mut p = [0u8; FactoryCalibration::LEN];
        assert_eq!(FactoryCalibration::parse(&p), None);
        p[1] = 0x9C;
        p[4..6].copy_from_slice(&10i16.to_be_bytes());
        p[6..8].copy_from_slice(&(-100i16).to_be_bytes());
        p[8..12].copy_from_slice(&1.0f32.to_be_bytes());
        p[12..16].copy_from_slice(&1.0f32.to_be_bytes());
        let a = Analog {
            factory: FactoryCalibration::parse(&p),
            sensor: None,
        };
        assert!(a.factory.is_some());
        // Raw 100 with offset −100 is exactly mid-scale.
        assert_eq!(a.convert(channel::LOW, 100), 2.5);
        assert_eq!(a.convert(channel::HIGH, -10), 0.0);
        p[12..16].copy_from_slice(&f32::NAN.to_be_bytes());
        assert_eq!(FactoryCalibration::parse(&p), None);
    }

    #[test]
    fn sensor_channel_selects_input() {
        let a = Analog {
            factory: None,
            sensor: builtin(11),
        };
        assert_eq!(a.input(channel::SENSOR), skip8::input::VIN);
        assert_eq!(a.convert(channel::SENSOR, 16384), 15.0);
        assert_eq!(a.convert(channel::HIGH, 16384), 5.0);
    }
}
