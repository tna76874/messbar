//! Known USB devices of the supported vendors, including those Messbar can
//! recognise but not read yet. Product names are in docs/KOMPATIBILITAET.md.

use crate::{cmdlist, escbus, gdx, skip8};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Gdx,
    Skip8,
    CmdList,
    EscBus,
    /// No open documentation of the protocol.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    /// Neutral name, used if the device does not report one.
    pub name: &'static str,
    pub protocol: Protocol,
}

const fn d(product_id: u16, name: &'static str, protocol: Protocol) -> KnownDevice {
    KnownDevice {
        vendor_id: gdx::USB_VID,
        product_id,
        name,
        protocol,
    }
}

const fn e(product_id: u16, name: &'static str, protocol: Protocol) -> KnownDevice {
    KnownDevice {
        vendor_id: escbus::USB_VID,
        product_id,
        name,
        protocol,
    }
}

pub const DEVICES: &[KnownDevice] = &[
    d(
        cmdlist::USB_PID,
        "Mehrkanal-Interface (USB)",
        Protocol::CmdList,
    ),
    d(
        skip8::USB_PID_THERMOMETER,
        "USB-Thermometer",
        Protocol::Skip8,
    ),
    d(
        skip8::USB_PID_ANALOG,
        "USB-Analog-Interface",
        Protocol::Skip8,
    ),
    d(
        skip8::USB_PID_MOTION,
        "USB-Bewegungssensor",
        Protocol::Skip8,
    ),
    d(0x0005, "Messwerterfasser mit Display", Protocol::Unknown),
    d(0x0006, "Spektrometer", Protocol::Unknown),
    d(
        skip8::USB_PID_CHROMATOGRAPH,
        "Gaschromatograph",
        Protocol::Skip8,
    ),
    d(0x0008, "Mehrkanal-Interface (kompakt)", Protocol::Unknown),
    d(0x0009, "Spektrometer", Protocol::Unknown),
    d(gdx::USB_PID, "Sensor", Protocol::Gdx),
    e(0x1000, "Messmodul (kaskadierbar)", Protocol::EscBus),
    e(0x1001, "Messmodul 2 (kaskadierbar)", Protocol::EscBus),
    e(0x1010, "Taschen-Messmodul", Protocol::Unknown),
    e(0x1011, "Taschen-Messmodul 2", Protocol::EscBus),
    e(0x1020, "Mobiles Messgerät", Protocol::EscBus),
    e(0x1021, "Mobiles Messgerät 2", Protocol::EscBus),
    e(0x1031, "Kleinmessmodul Spannung", Protocol::Unknown),
    e(0x1032, "Kleinmessmodul Stromstärke", Protocol::Unknown),
    e(0x1033, "Kleinmessmodul Zeit", Protocol::Unknown),
    e(0x1035, "Kleinmessmodul Temperatur", Protocol::Unknown),
    e(0x1038, "Kleinmessmodul pH-Wert", Protocol::Unknown),
    e(0x1040, "Leistungsanalysator", Protocol::Unknown),
    e(0x1042, "Stromrichter-Steuergerät", Protocol::Unknown),
    e(0x1043, "Maschinenprüfstand", Protocol::Unknown),
    e(0x1080, "Energie- und Leistungsmesser", Protocol::EscBus),
    e(
        0x1090,
        "Universelles Messinstrument Physik",
        Protocol::EscBus,
    ),
    e(
        0x10A0,
        "Universelles Messinstrument Chemie",
        Protocol::EscBus,
    ),
    e(
        0x10B0,
        "Universelles Messinstrument Biologie",
        Protocol::EscBus,
    ),
    e(0x1100, "Röntgengerät", Protocol::Unknown),
    e(0x1101, "Röntgengerät", Protocol::Unknown),
    e(0x1200, "Zeilenkamera", Protocol::Unknown),
];

pub fn find(vendor_id: u16, product_id: u16) -> Option<&'static KnownDevice> {
    DEVICES
        .iter()
        .find(|d| (d.vendor_id, d.product_id) == (vendor_id, product_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_ids_are_unique() {
        for (i, a) in DEVICES.iter().enumerate() {
            assert!(DEVICES[..i]
                .iter()
                .all(|b| (b.vendor_id, b.product_id) != (a.vendor_id, a.product_id)));
            // The catalogue and the driver must agree on what is supported.
            if a.vendor_id == escbus::USB_VID {
                assert_eq!(
                    a.protocol == Protocol::EscBus,
                    escbus::report_len(a.product_id).is_some()
                );
            }
        }
        for &p in escbus::USB_PIDS {
            assert_eq!(find(escbus::USB_VID, p).unwrap().protocol, Protocol::EscBus);
        }
        assert_eq!(find(gdx::USB_VID, 4).unwrap().protocol, Protocol::Skip8);
        assert!(find(0x1234, 4).is_none());
    }
}
