//! Fixed 8-byte packet protocol of older USB-only interfaces
//! (single-channel analog interface, USB thermometer, motion detector).
//!
//! # Host → device
//!
//! Every command is exactly 8 bytes: `[command, param0 … param6]`.
//!
//! # Device → host
//!
//! Every input report is 8 bytes. The two top bits of byte 0 select the kind:
//!
//! | `b0 & 0xC0` | kind                                                        |
//! |-------------|-------------------------------------------------------------|
//! | `0x00`      | measurements: `b0` = count (1–3), `b1` = rolling counter,   |
//! |             | then up to three signed 16-bit raw values (little-endian)   |
//! | `0x40`      | command response                                            |
//! | `0x80`      | response to `INIT`                                          |
//! | `0xC0`      | notification                                                |
//!
//! Response header bits: `0x20` error, `0x10` last packet, `0x08` first
//! packet, `0x07` number of payload bytes (including the echoed command id
//! in the first packet). [`Assembler`] joins multi-packet responses.
//!
//! The motion detector sends one signed 32-bit value (micrometres) per
//! packet instead of 16-bit values, see [`decode_motion`].

use crate::{err, DecodeError, Reader};

pub const USB_VID: u16 = 0x08F7;
/// Single-channel USB thermometer.
pub const USB_PID_THERMOMETER: u16 = 0x0002;
/// Single-channel analog sensor interface.
pub const USB_PID_ANALOG: u16 = 0x0003;
/// Chromatograph, behaves like the analog interface.
pub const USB_PID_CHROMATOGRAPH: u16 = 0x0007;
/// Ultrasonic motion detector (different measurement format).
pub const USB_PID_MOTION: u16 = 0x0004;

pub const PACKET_LEN: usize = 8;

pub mod cmd {
    pub const GET_STATUS: u8 = 0x10;
    pub const READ_LOCAL_NV_MEM: u8 = 0x17;
    pub const START_MEASUREMENTS: u8 = 0x18;
    pub const STOP_MEASUREMENTS: u8 = 0x19;
    pub const INIT: u8 = 0x1A;
    pub const SET_MEASUREMENT_PERIOD: u8 = 0x1B;
    pub const GET_MEASUREMENT_PERIOD: u8 = 0x1C;
    pub const SET_LED_STATE: u8 = 0x1D;
    pub const GET_SERIAL_NUMBER: u8 = 0x20;
    pub const READ_REMOTE_NV_MEM: u8 = 0x27;
    pub const GET_SENSOR_ID: u8 = 0x28;
    pub const SET_ANALOG_INPUT_CHANNEL: u8 = 0x29;
    pub const GET_ANALOG_INPUT_CHANNEL: u8 = 0x2A;
}

/// Analog input selection of the analog interface.
pub mod input {
    /// ±10 V input.
    pub const VIN: u8 = 1;
    /// 0–5 V input (used by most analog sensors).
    pub const VIN_LOW: u8 = 2;
}

const KIND_MASK: u8 = 0xC0;
const KIND_MEAS: u8 = 0x00;
const KIND_RESP: u8 = 0x40;
const KIND_INIT_RESP: u8 = 0x80;
const RESP_ERROR: u8 = 0x20;
const RESP_LAST: u8 = 0x10;
const RESP_FIRST: u8 = 0x08;
const RESP_NUMBYTES: u8 = 0x07;

/// Measurement tick of the analog interface.
pub const TICK_ANALOG_S: f64 = 0.001;
/// Measurement tick of the thermometer.
pub const TICK_THERMOMETER_S: f64 = 0.000128;
/// Measurement tick of the motion detector.
pub const TICK_MOTION_S: f64 = 0.001;
/// Minimum period of the motion detector.
pub const MIN_PERIOD_MOTION_S: f64 = 0.02;
/// Minimum period of the analog interface.
pub const MIN_PERIOD_ANALOG_S: f64 = 0.005;
/// Minimum period of the thermometer (≈ 0.5 s, multiple of its tick).
pub const MIN_PERIOD_THERMOMETER_S: f64 = 0.499_968;

/// Status codes of a rejected `INIT` while the interface is still powering up.
pub const STATUS_POWERING_UP: [u8; 2] = [0x40, 0x41];

/// Build an 8-byte command packet.
pub fn encode_command(command: u8, params: &[u8]) -> [u8; PACKET_LEN] {
    assert!(params.len() < PACKET_LEN, "too many parameters");
    let mut p = [0u8; PACKET_LEN];
    p[0] = command;
    p[1..1 + params.len()].copy_from_slice(params);
    p
}

/// `SET_MEASUREMENT_PERIOD` with the period given in device ticks.
pub fn set_period(period_s: f64, tick_s: f64) -> [u8; PACKET_LEN] {
    let ticks = (period_s / tick_s).round().clamp(1.0, u32::MAX as f64) as u32;
    encode_command(cmd::SET_MEASUREMENT_PERIOD, &ticks.to_le_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// Raw ADC values in sampling order.
    Measurement(Vec<i16>),
    /// First (or only) packet of a command response.
    Response {
        command: u8,
        error: bool,
        /// No continuation packets follow.
        last: bool,
        payload: Vec<u8>,
    },
    /// Continuation packet of a multi-packet response.
    Continuation {
        last: bool,
        payload: Vec<u8>,
    },
    Notification(Vec<u8>),
}

pub fn decode(packet: &[u8]) -> Result<Incoming, DecodeError> {
    if packet.len() < PACKET_LEN {
        return err(format!("Paket zu kurz ({} Bytes)", packet.len()));
    }
    let r = Reader(packet);
    let h = packet[0];
    match h & KIND_MASK {
        KIND_MEAS => {
            let n = (h as usize).min(3);
            let mut v = Vec::with_capacity(n);
            for i in 0..n {
                v.push(r.i16(2 + 2 * i)?);
            }
            Ok(Incoming::Measurement(v))
        }
        KIND_RESP | KIND_INIT_RESP => {
            let n = ((h & RESP_NUMBYTES) as usize).min(PACKET_LEN - 1);
            if h & RESP_FIRST != 0 {
                let payload = if n > 1 {
                    packet[2..1 + n].to_vec()
                } else {
                    Vec::new()
                };
                Ok(Incoming::Response {
                    command: packet[1],
                    error: h & RESP_ERROR != 0,
                    last: h & RESP_LAST != 0,
                    payload,
                })
            } else {
                Ok(Incoming::Continuation {
                    last: h & RESP_LAST != 0,
                    payload: packet[1..1 + n].to_vec(),
                })
            }
        }
        _ => Ok(Incoming::Notification(packet.to_vec())),
    }
}

/// A complete command response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub command: u8,
    /// Payload, or the status code of a rejected command.
    pub result: Result<Vec<u8>, u8>,
}

/// Joins the packets of a response (memory reads span many packets).
#[derive(Debug, Default)]
pub struct Assembler {
    partial: Option<(u8, Vec<u8>)>,
}

impl Assembler {
    /// Longest response: 128 bytes of sensor memory.
    const MAX: usize = 256;

    /// Feed one response packet, get the reply once it is complete.
    /// Measurements and notifications are ignored.
    pub fn push(&mut self, packet: Incoming) -> Option<Reply> {
        let last = match packet {
            Incoming::Response {
                command,
                error: true,
                payload,
                ..
            } => {
                self.partial = None;
                return Some(Reply {
                    command,
                    result: Err(payload.first().copied().unwrap_or(0)),
                });
            }
            Incoming::Response {
                command,
                last,
                payload,
                ..
            } => {
                self.partial = Some((command, payload));
                last
            }
            Incoming::Continuation { last, payload } => {
                let (_, data) = self.partial.as_mut()?;
                data.extend_from_slice(&payload);
                if data.len() > Self::MAX {
                    self.partial = None;
                    return None;
                }
                last
            }
            _ => return None,
        };
        if !last {
            return None;
        }
        let (command, data) = self.partial.take()?;
        Some(Reply {
            command,
            result: Ok(data),
        })
    }
}

/// Measurement packet of the motion detector: distance in metres.
/// `None` for all other packets.
pub fn decode_motion(packet: &[u8]) -> Option<f64> {
    if packet.len() < PACKET_LEN || packet[0] & KIND_MASK != KIND_MEAS || packet[0] == 0 {
        return None;
    }
    Reader(packet).i32(2).ok().map(|um| um as f64 * 1e-6)
}

/// Sensor identification number from a `GET_SENSOR_ID` payload; values
/// outside the valid range mean "not identified".
pub fn parse_sensor_id(payload: &[u8]) -> Result<u32, DecodeError> {
    let id = Reader(payload).u32(0)?;
    Ok(if id > 255 { 0 } else { id })
}

/// Firmware version from a `GET_STATUS` response payload (BCD encoded).
pub fn parse_status_version(payload: &[u8]) -> Result<String, DecodeError> {
    let r = Reader(payload);
    // BCD digits print correctly when formatted as hex.
    Ok(format!("{:x}.{:02x}", r.u8(2)?, r.u8(1)?))
}

/// Thermometer: raw value to °C.
pub fn thermometer_celsius(raw: i16) -> f64 {
    raw as f64 * 0.0078125
}

/// Analog interface: raw value to volts for the selected input.
pub fn analog_volts(raw: f64, input: u8) -> f64 {
    if input == input::VIN {
        raw * (10.0 / 32768.0)
    } else {
        raw * (2.5 / 32768.0) + 2.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_period_in_ticks() {
        let p = set_period(0.1, TICK_ANALOG_S);
        assert_eq!(p, [cmd::SET_MEASUREMENT_PERIOD, 100, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn decodes_measurements() {
        let p = [2, 7, 0x00, 0x0b, 0xff, 0xff, 0, 0];
        assert_eq!(decode(&p).unwrap(), Incoming::Measurement(vec![0x0b00, -1]));
        assert!((thermometer_celsius(0x0b00) - 22.0).abs() < 1e-9);
    }

    #[test]
    fn decodes_responses() {
        // default response: first+last, 2 bytes (cmd id + status)
        let p = [0x40 | 0x10 | 0x08 | 2, cmd::INIT, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            decode(&p).unwrap(),
            Incoming::Response {
                command: cmd::INIT,
                error: false,
                last: true,
                payload: vec![0]
            }
        );
        let e = [
            0x40 | 0x20 | 0x10 | 0x08 | 2,
            cmd::START_MEASUREMENTS,
            0x31,
            0,
            0,
            0,
            0,
            0,
        ];
        assert!(matches!(
            decode(&e).unwrap(),
            Incoming::Response { error: true, .. }
        ));
    }

    #[test]
    fn joins_multi_packet_responses() {
        let mut a = Assembler::default();
        let c = cmd::READ_REMOTE_NV_MEM;
        let mut push = |p: [u8; 8]| a.push(decode(&p).unwrap());
        // A continuation without a beginning is dropped.
        assert_eq!(push([0x40 | 0x10 | 1, 9, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(push([0x40 | 0x08 | 7, c, 1, 2, 3, 4, 5, 6]), None);
        // Measurements may arrive in between.
        assert_eq!(push([1, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(
            push([0x40 | 0x10 | 2, 7, 8, 0, 0, 0, 0, 0]),
            Some(Reply {
                command: c,
                result: Ok(vec![1, 2, 3, 4, 5, 6, 7, 8])
            })
        );
        assert_eq!(
            push([0x7a, c, 0x31, 0, 0, 0, 0, 0]),
            Some(Reply {
                command: c,
                result: Err(0x31)
            })
        );
    }

    #[test]
    fn motion_values_are_micrometres() {
        let mut p = [1, 5, 0, 0, 0, 0, 0, 0];
        p[2..6].copy_from_slice(&1_234_567i32.to_le_bytes());
        assert!((decode_motion(&p).unwrap() - 1.234567).abs() < 1e-12);
        assert_eq!(decode_motion(&[0x5a, 0x18, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn status_version_is_bcd() {
        assert_eq!(
            parse_status_version(&[0, 0x21, 0x01, 0, 0]).unwrap(),
            "1.21"
        );
    }

    #[test]
    fn voltage_conversion() {
        assert!((analog_volts(0.0, input::VIN_LOW) - 2.5).abs() < 1e-12);
        assert!((analog_volts(-32768.0, input::VIN_LOW)).abs() < 1e-12);
        assert!((analog_volts(16384.0, input::VIN) - 5.0).abs() < 1e-12);
    }
}
