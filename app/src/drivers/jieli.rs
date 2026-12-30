//! Documented RCSP read-only requests. Sources (GPL-3.0, independent framing):
//! https://github.com/Omega-Destroyer/PairFree/tree/67877f47ebce79ce2893799384f36ee48eb0e36e/docs
//! `qcy/PROTOCOL.md` §6 and `goboult/PROTOCOL.md`: firmware and battery attributes.

use headphone_driver_api::{
    BatteryReading, BleGatt, BleService, Capabilities, DeviceEvent, DeviceInfo, Driver, Outgoing,
    Request, Session, SessionError, Transport, Uuid,
};

pub struct JieLiDriver {
    pub service: u16,
}

impl Driver for JieLiDriver {
    fn id(&self) -> &'static str {
        "jieli"
    }
    fn model(&self) -> &'static str {
        "JieLi RCSP"
    }
    fn matches(&self, device: &DeviceInfo) -> bool {
        device.service_uuids.contains(&Uuid::from_u16(self.service))
            && device.name.as_deref().is_some_and(|name| {
                let name = name.to_ascii_lowercase();
                if self.service == 0xa002 {
                    name.starts_with("qcy ")
                } else {
                    name == "goboult buds"
                }
            })
    }
    fn transport(&self) -> Transport {
        let (write, notify) = if self.service == 0xa002 {
            (1, 2)
        } else {
            (0xae01, 0xae02)
        };
        Transport::Ble(BleGatt {
            name_prefixes: vec![],
            services: vec![BleService {
                service: Uuid::from_u16(self.service),
                write: Some(Uuid::from_u16(write)),
                notify: Some(Uuid::from_u16(notify)),
            }],
        })
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn requires_response(&self) -> bool {
        true
    }
    fn create_session(&self, _: &DeviceInfo) -> Box<dyn Session> {
        Box::new(Rcsp::default())
    }
}

#[derive(Default)]
struct Rcsp {
    pending: Vec<u8>,
    confirmed: bool,
}

const MAGIC: [u8; 3] = [0xfe, 0xdc, 0xba];

impl Session for Rcsp {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        vec![
            Outgoing::primary(vec![
                0xfe, 0xdc, 0xba, 0xc0, 3, 0, 6, 1, 0, 0, 0, 0x20, 0, 0xef,
            ]),
            Outgoing::primary(vec![
                0xfe, 0xdc, 0xba, 0xc0, 0xc1, 0, 5, 2, 0, 0, 0, 1, 0xef,
            ]),
        ]
    }
    fn encode(&mut self, _: Request) -> Result<Vec<Outgoing>, SessionError> {
        Err(SessionError::Unsupported)
    }
    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(start) = self.pending.windows(3).position(|window| window == MAGIC) {
            self.pending.drain(..start);
            let Some(header) = self.pending.get(..7) else {
                return events;
            };
            let size = 8 + usize::from(u16::from_be_bytes([header[5], header[6]]));
            if size > 520 {
                self.pending.remove(0);
                continue;
            }
            let Some(frame) = self.pending.get(..size) else {
                return events;
            };
            if frame[size - 1] != 0xef {
                self.pending.remove(0);
                continue;
            }
            if frame[3] & 0x80 == 0 {
                match (frame[4], &frame[7..size - 1]) {
                    (3, [0, 1, 3, 5, _, _, ..]) => self.confirmed = true,
                    (0xc1, [0, 2, 4, 0, left, right, case]) if self.confirmed => {
                        let level = |raw: u8| {
                            let value = raw & 0x7f;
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
                            charging: Some(case & 0x80 != 0),
                        });
                    }
                    _ => {}
                }
            }
            self.pending.drain(..size);
        }
        let tail = self.pending.len().saturating_sub(2);
        self.pending.drain(..tail);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_rcsp_target_reply_and_valid_battery_frame() {
        let mut session = Rcsp::default();
        let reply = [0xfe, 0xdc, 0xba, 0, 3, 0, 6, 0, 1, 3, 5, 0x12, 0x34, 0xef];
        let battery = [
            0xfe, 0xdc, 0xba, 0, 0xc1, 0, 7, 0, 2, 4, 0, 80, 90, 0xbf, 0xef,
        ];
        assert!(session.feed(&battery).is_empty());
        assert!(session.feed(&reply[..6]).is_empty());
        assert!(session.feed(&reply[6..]).is_empty());
        let mut invalid = battery;
        invalid[14] = 0;
        assert!(session.feed(&invalid).is_empty());
        assert_eq!(
            session.feed(&battery),
            [
                DeviceEvent::Battery {
                    left: Some(BatteryReading::Percent(80)),
                    right: Some(BatteryReading::Percent(90))
                },
                DeviceEvent::Case {
                    level: Some(BatteryReading::Percent(63)),
                    charging: Some(true)
                },
            ]
        );
    }
}
