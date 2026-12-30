//! Plaintext proximity fields only. A company ID and model code are not
//! proof of origin: clones can advertise the same values.
//!
//! Sources: https://github.com/hmclmcbbs/podctl/blob/6dd00237d74cfb7269ec9267f065c29858b8d6cb/src/ble.rs
//! and https://github.com/Gumko/airpods-native-win/blob/8f5479099df5cbfa9369e45c2d65225ba4e43bf8/crates/airpods-protocol/src/models.rs

use headphone_driver_api::{BatteryReading, DeviceEvent};

pub(crate) const COMPANY: u16 = 0x004c;

pub(crate) fn name_matches(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    [
        "airpods",
        "airpods 1",
        "airpods 2",
        "airpods 3",
        "airpods 4",
        "airpods 4 anc",
        "airpods pro",
        "airpods pro 2",
        "airpods max",
    ]
    .contains(&name.as_str())
}

pub(crate) fn clone_candidate(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    name.starts_with("airpods ")
        || name.starts_with("air pods")
        || name.ends_with(" pods")
        || name == "pods"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Proximity {
    pub(crate) left: Option<BatteryReading>,
    pub(crate) right: Option<BatteryReading>,
    pub(crate) case: Option<BatteryReading>,
    pub(crate) charging: bool,
    pub(crate) lid_open: bool,
}

impl Proximity {
    pub(crate) fn events(self) -> [DeviceEvent; 3] {
        [
            DeviceEvent::Battery {
                left: self.left,
                right: self.right,
            },
            DeviceEvent::Case {
                level: self.case,
                charging: Some(self.charging),
            },
            DeviceEvent::LidOpen(self.lid_open),
        ]
    }
}

pub(crate) fn parse(company: u16, bytes: &[u8]) -> Option<Proximity> {
    if company != COMPANY {
        return None;
    }
    let [0x07, size, 0x01, lo, hi, status, buds, case, lid, ..] = *bytes else {
        return None;
    };
    if bytes.len() < 11 || bytes.len() != usize::from(size) + 2 {
        return None;
    }
    let model = u16::from_le_bytes([lo, hi]);
    if !matches!(
        model,
        0x2002 | 0x200f | 0x2013 | 0x2019 | 0x201b | 0x200e | 0x2014 | 0x2024 | 0x200a | 0x201f
    ) {
        return None;
    }
    let percent = |n: u8| (n <= 10).then_some(BatteryReading::Percent(n * 10));
    let primary = percent(buds & 0x0f);
    let secondary = percent(buds >> 4);
    let (left, right) = if status & 0x20 != 0 {
        (primary, secondary)
    } else {
        (secondary, primary)
    };
    let case_level = percent(case & 0x0f);
    Some(Proximity {
        left,
        right,
        case: case_level,
        charging: case & 0x40 != 0,
        lid_open: lid & 0x08 == 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plaintext_and_rejects_bad_manufacturer_length_and_model() {
        let mut packet = [0; 27];
        packet[..11].copy_from_slice(&[7, 25, 1, 0x24, 0x20, 0x20, 0x87, 0x46, 8, 0, 0]);
        assert_eq!(
            parse(COMPANY, &packet),
            Some(Proximity {
                left: Some(BatteryReading::Percent(70)),
                right: Some(BatteryReading::Percent(80)),
                case: Some(BatteryReading::Percent(60)),
                charging: true,
                lid_open: false,
            })
        );
        assert_eq!(parse(0x0102, &packet), None);
        assert_eq!(parse(COMPANY, &packet[..26]), None);
        packet[3] = 0xff;
        assert_eq!(parse(COMPANY, &packet), None);
    }

    #[test]
    fn a_name_can_select_a_compatibility_profile_but_is_not_proof_of_origin() {
        assert!(name_matches("AirPods Pro"));
        assert!(!name_matches("AirPods Pro Replica"));
        assert!(clone_candidate("AirPods Pro Replica"));
        assert!(!clone_candidate("Redmi Buds 6 Lite"));
        assert!(!name_matches("Redmi Buds 6 Lite"));
    }
}
