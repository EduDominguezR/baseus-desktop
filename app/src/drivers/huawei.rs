//! Huawei MBB wire facts: https://github.com/wtshelyx/FreeBuds6i_Assistant/blob/98609743ba9582fe2f621c4c69d848cfa9e78900/notes/mbb-protocol-wiki.md
//! The documented battery and mode messages were captured on FreeBuds 4i.
use headphone_driver_api::{
    AncMode, BatteryReading, Capabilities, DeviceEvent, DeviceInfo, Driver, Outgoing, Request,
    Session, SessionError, Transport, RFCOMM_SPP,
};

pub struct HuaweiDriver;

impl Driver for HuaweiDriver {
    fn id(&self) -> &'static str {
        "huawei"
    }
    fn model(&self) -> &'static str {
        "HUAWEI FreeBuds 4i"
    }
    fn matches(&self, device: &DeviceInfo) -> bool {
        device
            .name
            .as_deref()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(self.model()))
    }
    fn transport(&self) -> Transport {
        Transport::Rfcomm {
            service: RFCOMM_SPP,
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn requires_response(&self) -> bool {
        true
    }
    fn create_session(&self, _: &DeviceInfo) -> Box<dyn Session> {
        Box::new(Mbb::default())
    }
}

#[derive(Default)]
struct Mbb {
    pending: Vec<u8>,
    mode_reported: bool,
}

fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |mut value, byte| {
        value ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            let polynomial = if value & 0x8000 != 0 { 0x1021 } else { 0 };
            value = (value << 1) ^ polynomial;
        }
        value
    })
}

fn message(service: u8, command: u8, parameters: &[u8]) -> Outgoing {
    let mut bytes = vec![0x5a, 0, 3 + parameters.len() as u8, 0, service, command];
    bytes.extend_from_slice(parameters);
    bytes.extend(crc(&bytes).to_be_bytes());
    Outgoing::primary(bytes)
}

impl Session for Mbb {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        vec![message(1, 8, &[]), message(43, 42, &[])]
    }

    fn encode(&mut self, request: Request) -> Result<Vec<Outgoing>, SessionError> {
        if !self.mode_reported {
            return Err(SessionError::Unsupported);
        }
        let bytes = match request {
            Request::SetAnc {
                mode: AncMode::Off, ..
            } => [0, 0],
            Request::SetAnc {
                mode: AncMode::NoiseCancelling,
                ..
            } => [1, 255],
            Request::SetAnc {
                mode: AncMode::Transparency,
                ..
            } => [2, 255],
            _ => return Err(SessionError::Unsupported),
        };
        Ok(vec![
            message(43, 4, &[1, 2, bytes[0], bytes[1]]),
            message(43, 42, &[]),
        ])
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(start) = self.pending.iter().position(|&byte| byte == 0x5a) {
            self.pending.drain(..start);
            let Some(&length) = self.pending.get(2) else {
                return events;
            };
            if self.pending[1] != 0 || length < 3 {
                self.pending.remove(0);
                continue;
            }
            let total = usize::from(length) + 5;
            let Some(frame) = self.pending.get(..total) else {
                return events;
            };
            if crc(&frame[..total - 2]).to_be_bytes() != frame[total - 2..] {
                self.pending.remove(0);
                continue;
            }
            let values = &frame[6..total - 2];
            match (frame[4], frame[5], values) {
                (1, 8 | 39, [1, 1, _, 2, 3, left, right, case, 3, 3, _, _, charging]) => {
                    let level = |value| {
                        (1..=100)
                            .contains(&value)
                            .then_some(BatteryReading::Percent(value))
                    };
                    events.push(DeviceEvent::Battery {
                        left: level(*left),
                        right: level(*right),
                    });
                    events.push(DeviceEvent::Case {
                        level: level(*case),
                        charging: Some(*charging == 1),
                    });
                }
                (43, 42, [1, 2, _, mode]) => {
                    if let Some(mode) = AncMode::UI_MODES.get(usize::from(*mode)).copied() {
                        if !self.mode_reported {
                            events.push(DeviceEvent::AncControl(true));
                        }
                        self.mode_reported = true;
                        events.push(DeviceEvent::Anc(mode));
                    }
                }
                _ => {}
            }
            self.pending.drain(..total);
        }
        self.pending.clear();
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_battery_crc_and_failed_anc_probe() {
        let bytes = [
            0x5a, 0, 16, 0, 1, 39, 1, 1, 90, 2, 3, 90, 100, 15, 3, 3, 0, 0, 1, 0xbe, 0xd9,
        ];
        let mut session = Mbb::default();
        assert!(session.feed(&bytes[..5]).is_empty());
        assert_eq!(
            session.feed(&bytes[5..]),
            [
                DeviceEvent::Battery {
                    left: Some(BatteryReading::Percent(90)),
                    right: Some(BatteryReading::Percent(100))
                },
                DeviceEvent::Case {
                    level: Some(BatteryReading::Percent(15)),
                    charging: Some(true)
                },
            ]
        );
        let request = Request::SetAnc {
            mode: AncMode::NoiseCancelling,
            level: None,
        };
        assert_eq!(session.encode(request), Err(SessionError::Unsupported));
        assert_eq!(
            session.feed(&message(43, 42, &[1, 2, 0, 0]).bytes),
            [
                DeviceEvent::AncControl(true),
                DeviceEvent::Anc(AncMode::Off)
            ]
        );
        assert_eq!(session.encode(request).unwrap()[1], message(43, 42, &[]));
    }
}
