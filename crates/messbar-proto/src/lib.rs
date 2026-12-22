//! Pure protocol codecs, free of any I/O.
//!
//! Every protocol lives in its own module and only turns bytes into typed
//! messages and back. Transports (USB HID, Bluetooth LE, serial, …) and the
//! async device logic live in `messbar-drivers`. Keeping the codecs pure
//! makes them easy to unit-test with captured byte sequences.
//!
//! * [`gdx`]   – framed command/response protocol of current wireless/USB
//!   sensors (variable length packets, USB HID and BLE).
//! * [`skip8`] – fixed 8-byte packet protocol of older USB-only interfaces.
//! * [`cmdlist`] – text protocol of the oldest multi-channel interface
//!   (USB and serial).
//! * [`escbus`] – addressed commands to cascadable measuring modules.
//! * [`sensor`] – identification and calibration of plug-in analog sensors.
//! * [`catalog`] – all known USB ids, including devices not yet supported.

pub mod catalog;
pub mod cmdlist;
pub mod escbus;
pub mod gdx;
pub mod sensor;
pub mod skip8;

/// Error produced while decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DecodeError {}

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T, DecodeError> {
    Err(DecodeError(msg.into()))
}

/// Little-endian readers with bounds checks.
pub(crate) struct Reader<'a>(pub &'a [u8]);

impl Reader<'_> {
    fn bytes<const N: usize>(&self, at: usize) -> Result<[u8; N], DecodeError> {
        self.0
            .get(at..at + N)
            .map(|s| s.try_into().unwrap())
            .ok_or_else(|| {
                DecodeError(format!(
                    "Paket zu kurz: brauche {} Bytes, habe {}",
                    at + N,
                    self.0.len()
                ))
            })
    }
    pub fn u8(&self, at: usize) -> Result<u8, DecodeError> {
        Ok(self.bytes::<1>(at)?[0])
    }
    pub fn u16(&self, at: usize) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.bytes(at)?))
    }
    pub fn i16(&self, at: usize) -> Result<i16, DecodeError> {
        Ok(i16::from_le_bytes(self.bytes(at)?))
    }
    pub fn u32(&self, at: usize) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.bytes(at)?))
    }
    pub fn i32(&self, at: usize) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.bytes(at)?))
    }
    pub fn u64(&self, at: usize) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.bytes(at)?))
    }
    pub fn f32(&self, at: usize) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.bytes(at)?))
    }
    pub fn f64(&self, at: usize) -> Result<f64, DecodeError> {
        Ok(f64::from_le_bytes(self.bytes(at)?))
    }
    /// Zero terminated string inside a fixed size field.
    pub fn cstr(&self, at: usize, len: usize) -> Result<String, DecodeError> {
        let field = self
            .0
            .get(at..at + len)
            .ok_or_else(|| DecodeError(format!("Textfeld außerhalb des Pakets ({at}+{len})")))?;
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        Ok(String::from_utf8_lossy(&field[..end]).trim().to_string())
    }
}

/// Iterate the set bit positions of a channel mask, lowest first.
pub fn mask_bits(mask: u32) -> impl Iterator<Item = u8> {
    (0..32u8).filter(move |i| mask & (1 << i) != 0)
}

/// Build a channel mask from channel numbers.
pub fn bits_mask(channels: &[u8]) -> u32 {
    channels
        .iter()
        .filter(|&&c| c < 32)
        .fold(0, |m, &c| m | (1 << c))
}
