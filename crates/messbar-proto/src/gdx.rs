//! Framed command/response protocol ("GDX" family).
//!
//! # Framing
//!
//! Every packet, in both directions, starts with a 4 byte header:
//!
//! | byte | meaning                                                    |
//! |------|------------------------------------------------------------|
//! | 0    | packet type (`0x58` = host command, `0x20` = measurement)  |
//! | 1    | total packet length including header                       |
//! | 2    | rolling counter (host decrements it for every command)     |
//! | 3    | checksum: sum of all other bytes, modulo 256               |
//!
//! Byte 4 of a command is the command id, followed by its parameters.
//! Responses echo the command id at byte 4 and the rolling counter at byte 5;
//! the response payload starts at byte 6. All integers are little-endian.
//!
//! Transports split packets into chunks (BLE: 20 bytes, USB HID: 63 bytes
//! plus one length byte per report); [`Reassembler`] joins them again.

use crate::{err, mask_bits, DecodeError, Reader};

pub const PACKET_COMMAND: u8 = 0x58;
pub const PACKET_MEASUREMENT: u8 = 0x20;

/// USB vendor/product id of devices speaking this protocol over HID.
pub const USB_VID: u16 = 0x08F7;
pub const USB_PID: u16 = 0x0010;

/// BLE service and characteristics.
pub const BLE_SERVICE: &str = "d91714ef-28b9-4f91-ba16-f0d9a604f112";
pub const BLE_COMMAND_CHAR: &str = "f4bf14a6-c7d5-4b6d-8aa8-df1a7c83adcb";
pub const BLE_RESPONSE_CHAR: &str = "b41e6675-a329-40e0-aa01-44d2f444babe";
/// Advertised name prefix of BLE devices.
pub const BLE_NAME_PREFIX: &str = "GDX";

/// Max bytes per BLE write.
pub const BLE_CHUNK: usize = 20;
/// Max payload bytes per USB HID report (one byte is used for the length).
pub const HID_CHUNK: usize = 63;

/// Lower limit for the sampling period used by reference implementations.
pub const MIN_PERIOD_US: u32 = 10_000;

/// Command ids.
pub mod cmd {
    pub const GET_STATUS: u8 = 0x10;
    pub const START_MEASUREMENTS: u8 = 0x18;
    pub const STOP_MEASUREMENTS: u8 = 0x19;
    pub const INIT: u8 = 0x1A;
    pub const SET_MEASUREMENT_PERIOD: u8 = 0x1B;
    pub const GET_SENSOR_INFO: u8 = 0x50;
    pub const GET_SENSOR_IDS: u8 = 0x51;
    pub const DISCONNECT: u8 = 0x54;
    pub const GET_INFO: u8 = 0x55;
    pub const GET_DEFAULT_SENSORS_MASK: u8 = 0x56;
}

/// Measurement packet sub-types (byte 4 of a measurement packet).
pub mod meas {
    pub const NORMAL_REAL32: u8 = 0x06;
    pub const WIDE_REAL32: u8 = 0x07;
    pub const SINGLE_CHANNEL_REAL32: u8 = 0x08;
    pub const SINGLE_CHANNEL_INT32: u8 = 0x09;
    pub const APERIODIC_REAL32: u8 = 0x0A;
    pub const APERIODIC_INT32: u8 = 0x0B;
    pub const START_TIME: u8 = 0x0C;
    pub const DROPPED: u8 = 0x0D;
    pub const PERIOD: u8 = 0x0E;
}

// ---------------------------------------------------------------- commands

/// Command payloads (command id + parameters, without the 4 byte header).
pub mod payload {
    use super::cmd;

    /// Fixed unlock sequence sent first after connecting.
    pub const INIT: [u8; 21] = [
        cmd::INIT,
        0xa5,
        0x4a,
        0x06,
        0x49,
        0x07,
        0x48,
        0x08,
        0x47,
        0x09,
        0x46,
        0x0a,
        0x45,
        0x0b,
        0x44,
        0x0c,
        0x43,
        0x0d,
        0x42,
        0x0e,
        0x41,
    ];
    pub const GET_STATUS: [u8; 1] = [cmd::GET_STATUS];
    pub const GET_INFO: [u8; 1] = [cmd::GET_INFO];
    pub const GET_SENSOR_IDS: [u8; 1] = [cmd::GET_SENSOR_IDS];
    pub const GET_DEFAULT_SENSORS_MASK: [u8; 1] = [cmd::GET_DEFAULT_SENSORS_MASK];
    pub const DISCONNECT: [u8; 1] = [cmd::DISCONNECT];
    pub const STOP_MEASUREMENTS: [u8; 7] =
        [cmd::STOP_MEASUREMENTS, 0xff, 0x00, 0xff, 0xff, 0xff, 0xff];

    pub fn get_sensor_info(channel: u8) -> [u8; 2] {
        [cmd::GET_SENSOR_INFO, channel]
    }

    pub fn set_measurement_period(period_us: u32) -> [u8; 11] {
        let p = period_us.to_le_bytes();
        [
            cmd::SET_MEASUREMENT_PERIOD,
            0xff,
            0x00,
            p[0],
            p[1],
            p[2],
            p[3],
            0,
            0,
            0,
            0,
        ]
    }

    pub fn start_measurements(channel_mask: u32) -> [u8; 15] {
        let m = channel_mask.to_le_bytes();
        [
            cmd::START_MEASUREMENTS,
            0xff,
            0x01,
            m[0],
            m[1],
            m[2],
            m[3],
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ]
    }
}

/// Wrap a command payload into a complete packet.
pub fn encode_command(rolling_counter: u8, payload: &[u8]) -> Vec<u8> {
    let len = 4 + payload.len();
    assert!(len <= u8::MAX as usize, "command too long");
    let mut p = Vec::with_capacity(len);
    p.extend_from_slice(&[PACKET_COMMAND, len as u8, rolling_counter, 0]);
    p.extend_from_slice(payload);
    p[3] = checksum(&p);
    p
}

/// Sum of all bytes except the checksum byte itself, modulo 256.
pub fn checksum(packet: &[u8]) -> u8 {
    packet
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 3)
        .fold(0u8, |acc, (_, &b)| acc.wrapping_add(b))
}

// ---------------------------------------------------------------- reassembly

/// Joins transport chunks into complete packets using the length byte.
#[derive(Debug, Default)]
pub struct Reassembler {
    buf: Vec<u8>,
}

impl Reassembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one chunk, get all packets completed by it.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while self.buf.len() >= 2 {
            let len = self.buf[1] as usize;
            if len < 4 {
                // Not a valid header – resynchronise by dropping the buffer.
                self.buf.clear();
                break;
            }
            if self.buf.len() < len {
                break;
            }
            out.push(self.buf.drain(..len).collect());
        }
        out
    }

    pub fn reset(&mut self) {
        self.buf.clear();
    }
}

// ---------------------------------------------------------------- incoming

/// A decoded incoming packet.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Response {
        command: u8,
        rolling_counter: u8,
        payload: Vec<u8>,
    },
    Measurement(Vec<(u8, f64)>),
    /// Valid packet without data for the application (timing info, …).
    Ignored,
}

/// Decode one complete packet from the [`Reassembler`].
pub fn decode(packet: &[u8]) -> Result<Incoming, DecodeError> {
    let r = Reader(packet);
    if r.u8(0)? == PACKET_MEASUREMENT {
        return decode_measurement(packet).map(|v| {
            if v.is_empty() {
                Incoming::Ignored
            } else {
                Incoming::Measurement(v)
            }
        });
    }
    Ok(Incoming::Response {
        command: r.u8(4)?,
        rolling_counter: r.u8(5)?,
        payload: packet.get(6..).unwrap_or_default().to_vec(),
    })
}

/// Decode a measurement packet into `(channel, value)` pairs in the order
/// they were sampled (all channels of sample 0, then sample 1, …).
pub fn decode_measurement(packet: &[u8]) -> Result<Vec<(u8, f64)>, DecodeError> {
    let r = Reader(packet);
    let kind = r.u8(4)?;
    let (channels, count, mut at, float): (Vec<u8>, usize, usize, bool) = match kind {
        meas::NORMAL_REAL32 => (
            mask_bits(r.u16(5)? as u32).collect(),
            r.u8(7)? as usize,
            9,
            true,
        ),
        meas::WIDE_REAL32 => (mask_bits(r.u32(5)?).collect(), r.u8(9)? as usize, 11, true),
        meas::SINGLE_CHANNEL_REAL32 | meas::APERIODIC_REAL32 => {
            (vec![r.u8(6)?], r.u8(7)? as usize, 8, true)
        }
        meas::SINGLE_CHANNEL_INT32 | meas::APERIODIC_INT32 => {
            (vec![r.u8(6)?], r.u8(7)? as usize, 8, false)
        }
        meas::START_TIME | meas::DROPPED | meas::PERIOD => return Ok(Vec::new()),
        other => return err(format!("unbekannter Messpakettyp 0x{other:02x}")),
    };
    let mut out = Vec::with_capacity(count * channels.len());
    for _ in 0..count {
        for &ch in &channels {
            let v = if float {
                r.f32(at)? as f64
            } else {
                r.i32(at)? as f64
            };
            out.push((ch, v));
            at += 4;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- responses

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub main_firmware: String,
    pub radio_firmware: String,
    pub battery_percent: u8,
    pub charging_state: u8,
}

pub fn parse_status(p: &[u8]) -> Result<Status, DecodeError> {
    let r = Reader(p);
    Ok(Status {
        main_firmware: format!("{}.{}", r.u8(2)?, r.u8(3)?),
        radio_firmware: format!("{}.{}", r.u8(6)?, r.u8(9)?),
        battery_percent: r.u8(10)?,
        charging_state: r.u8(11)?,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub order_code: String,
    pub serial: String,
    pub name: String,
}

pub fn parse_info(p: &[u8]) -> Result<Info, DecodeError> {
    let r = Reader(p);
    Ok(Info {
        order_code: r.cstr(0, 16)?,
        serial: r.cstr(16, 16)?,
        name: r.cstr(32, 32)?,
    })
}

/// Responses carrying a single 32 bit mask (sensor ids, default sensors).
pub fn parse_mask(p: &[u8]) -> Result<u32, DecodeError> {
    Reader(p).u32(0)
}

/// Responses to start/stop: first payload byte is 0 on success.
pub fn parse_ack(p: &[u8]) -> Result<(), DecodeError> {
    match Reader(p).u8(0)? {
        0 => Ok(()),
        code => err(format!("Gerät meldet Fehlercode 0x{code:02x}")),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SensorInfo {
    pub number: u8,
    pub sensor_id: u32,
    /// 0 = real, 1 = integer.
    pub value_type: u8,
    /// 0 = periodic, 1 = aperiodic (event based).
    pub mode: u8,
    pub description: String,
    pub unit: String,
    pub uncertainty: f64,
    pub min_value: f64,
    pub max_value: f64,
    pub min_period_us: u32,
    pub max_period_us: u64,
    pub typical_period_us: u32,
    pub granularity_us: u32,
    pub mutual_exclusion_mask: u32,
}

/// Parse a sensor info response. `Ok(None)` for empty slots (sensor id 0).
pub fn parse_sensor_info(p: &[u8]) -> Result<Option<SensorInfo>, DecodeError> {
    let r = Reader(p);
    let sensor_id = r.u32(2)?;
    if sensor_id == 0 {
        return Ok(None);
    }
    Ok(Some(SensorInfo {
        number: r.u8(0)?,
        sensor_id,
        value_type: r.u8(6)?,
        mode: r.u8(7)?,
        description: r.cstr(8, 60)?,
        unit: r.cstr(68, 32)?,
        uncertainty: r.f64(100)?,
        min_value: r.f64(108)?,
        max_value: r.f64(116)?,
        min_period_us: r.u32(124)?,
        max_period_us: r.u64(128)?,
        typical_period_us: r.u32(136)?,
        granularity_us: r.u32(140)?,
        mutual_exclusion_mask: r.u32(144)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_framing() {
        let p = encode_command(0xfe, &payload::GET_STATUS);
        assert_eq!(p.len(), 5);
        assert_eq!(&p[..3], &[0x58, 5, 0xfe]);
        assert_eq!(
            p[3],
            0x58u8.wrapping_add(5).wrapping_add(0xfe).wrapping_add(0x10)
        );
        assert_eq!(checksum(&p), p[3]);
    }

    #[test]
    fn period_and_mask_encoding() {
        let p = payload::set_measurement_period(100_000);
        assert_eq!(&p[3..7], &100_000u32.to_le_bytes());
        let s = payload::start_measurements(0b10_0010);
        assert_eq!(s[3], 0x22);
    }

    #[test]
    fn reassembles_chunks() {
        let mut packet = vec![0x4e, 30, 0xfd, 0x00, cmd::GET_INFO, 0xfd];
        packet.resize(30, 0xaa);
        let mut r = Reassembler::new();
        assert!(r.push(&packet[..20]).is_empty());
        let out = r.push(&packet[20..]);
        assert_eq!(out, vec![packet.clone()]);
        // two packets in one chunk
        let mut two = packet.clone();
        two.extend_from_slice(&packet);
        assert_eq!(r.push(&two).len(), 2);
    }

    fn measurement(kind: u8, header: &[u8], values: &[f32]) -> Vec<u8> {
        let mut p = vec![PACKET_MEASUREMENT, 0, 0, 0, kind];
        p.extend_from_slice(header);
        for v in values {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p[1] = p.len() as u8;
        p
    }

    #[test]
    fn decodes_normal_measurement() {
        // channels 1 and 3, two samples each, interleaved
        let p = measurement(
            meas::NORMAL_REAL32,
            &[0b1010, 0, 2, 0],
            &[1.0, 3.0, 1.5, 3.5],
        );
        let v = decode_measurement(&p).unwrap();
        assert_eq!(v, vec![(1, 1.0), (3, 3.0), (1, 1.5), (3, 3.5)]);
        assert_eq!(decode(&p).unwrap(), Incoming::Measurement(v));
    }

    #[test]
    fn decodes_single_int_measurement() {
        let mut p = vec![
            PACKET_MEASUREMENT,
            0,
            0,
            0,
            meas::SINGLE_CHANNEL_INT32,
            0,
            5,
            1,
        ];
        p.extend_from_slice(&(-7i32).to_le_bytes());
        p[1] = p.len() as u8;
        assert_eq!(decode_measurement(&p).unwrap(), vec![(5, -7.0)]);
    }

    #[test]
    fn decodes_response_and_sensor_info() {
        let mut p = vec![0u8; 148];
        p[0] = 1;
        p[2..6].copy_from_slice(&4242u32.to_le_bytes());
        p[8..19].copy_from_slice(b"Temperature");
        p[68..71].copy_from_slice("°C".as_bytes());
        p[124..128].copy_from_slice(&10_000u32.to_le_bytes());
        p[136..140].copy_from_slice(&500_000u32.to_le_bytes());
        p[144..148].copy_from_slice(&0b100u32.to_le_bytes());
        let s = parse_sensor_info(&p).unwrap().unwrap();
        assert_eq!(s.number, 1);
        assert_eq!(s.description, "Temperature");
        assert_eq!(s.unit, "°C");
        assert_eq!(s.typical_period_us, 500_000);
        assert_eq!(s.mutual_exclusion_mask, 4);

        let mut empty = p.clone();
        empty[2..6].fill(0);
        assert_eq!(parse_sensor_info(&empty).unwrap(), None);

        let mut resp = vec![0x4e, 0, 0xfa, 0, cmd::GET_SENSOR_INFO, 0xfa];
        resp.extend_from_slice(&p);
        resp[1] = resp.len() as u8;
        match decode(&resp).unwrap() {
            Incoming::Response {
                command,
                rolling_counter,
                payload,
            } => {
                assert_eq!(command, cmd::GET_SENSOR_INFO);
                assert_eq!(rolling_counter, 0xfa);
                assert_eq!(payload.len(), 148);
            }
            other => panic!("{other:?}"),
        }
    }
}
