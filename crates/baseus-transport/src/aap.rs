//! Wire facts from LibrePods' Windows draft, not its implementation:
//! https://github.com/arctumn/librepods/blob/857ff335b58fa35b3a76fb24d58d773f33acff29/crossplatform/windows/daemon/src/aap.rs

use headphone_driver_api::{AncMode, BatteryReading, DeviceEvent};

const HEADER: [u8; 4] = [4, 0, 4, 0];
pub(crate) const PSM: u16 = 0x1001;
pub(crate) const INIT: [&[u8]; 3] = [
    &[0, 0, 4, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    &[4, 0, 4, 0, 0x4d, 0, 0xff, 0, 0, 0, 0, 0, 0, 0],
    &[4, 0, 4, 0, 0x0f, 0, 0xff, 0xff, 0xff, 0xff],
];

pub(crate) fn set_mode(mode: AncMode) -> Option<[u8; 11]> {
    let value = match mode {
        AncMode::Off => 1,
        AncMode::NoiseCancelling => 2,
        AncMode::Transparency => 3,
        _ => return None,
    };
    Some([4, 0, 4, 0, 9, 0, 0x0d, value, 0, 0, 0])
}

pub(crate) fn events(packet: &[u8]) -> Vec<DeviceEvent> {
    let Some(body) = packet.strip_prefix(&HEADER) else {
        return Vec::new();
    };
    match body {
        [9, 0, 0x0d, raw, ..] => {
            let mode = match raw {
                1 => AncMode::Off,
                2 => AncMode::NoiseCancelling,
                3 => AncMode::Transparency,
                4 => AncMode::Adaptive,
                _ => return Vec::new(),
            };
            vec![DeviceEvent::Anc(mode)]
        }
        [4, 0, count, components @ ..] if usize::from(*count) * 5 <= components.len() => {
            let mut events = Vec::new();
            let (mut left, mut right) = (None, None);
            let mut has_earbuds = false;
            for item in components
                .as_chunks::<5>()
                .0
                .iter()
                .take(usize::from(*count))
            {
                let raw = item[2];
                let status = item[3];
                let level = (raw <= 100 && status != 4).then_some(BatteryReading::Percent(raw));
                match item[0] {
                    1 if level.is_some() => events.push(DeviceEvent::GlobalBattery(raw)),
                    2 => {
                        right = level;
                        has_earbuds = true;
                    }
                    4 => {
                        left = level;
                        has_earbuds = true;
                    }
                    8 => events.push(DeviceEvent::Case {
                        level,
                        charging: Some(matches!(status, 1 | 5)),
                    }),
                    _ => {}
                }
            }
            if has_earbuds {
                events.push(DeviceEvent::Battery { left, right });
            }
            events
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_battery_and_reported_anc_without_guessing() {
        assert_eq!(
            events(&[4, 0, 4, 0, 9, 0, 13, 2]),
            [DeviceEvent::Anc(AncMode::NoiseCancelling)]
        );
        let battery = [4, 0, 4, 0, 4, 0, 2, 4, 0, 80, 2, 0, 8, 0, 60, 5, 0];
        assert_eq!(
            events(&battery),
            [
                DeviceEvent::Case {
                    level: Some(BatteryReading::Percent(60)),
                    charging: Some(true)
                },
                DeviceEvent::Battery {
                    left: Some(BatteryReading::Percent(80)),
                    right: None
                },
            ]
        );
        assert!(events(&battery[..16]).is_empty());
        assert_eq!(
            set_mode(AncMode::Transparency).unwrap(),
            [4, 0, 4, 0, 9, 0, 13, 3, 0, 0, 0]
        );
    }
}
