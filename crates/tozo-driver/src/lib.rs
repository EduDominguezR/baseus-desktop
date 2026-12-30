//! TOZO NC20 Pro driver (experimental, BLE).
//!
//! Protocol reference: <https://github.com/lucaciuc/TOZO> at commit
//! `ef4e83b96f49e66e360a3cc84077dd5175c5943a` (`Ble/TozoProtocol.cs`,
//! `Ble/TozoDeviceManager.cs`, `Ble/BleService.cs`). The repository has no
//! visible license file; only wire facts were used and the code is original.
//!
//! The NC20 Pro exposes two GATT services: Airoha (`a101`) and JuXin
//! (`b611`). JuXin acts as a master bridge: Airoha payloads sent to `b611`
//! are routed internally, so the session addresses that endpoint instead of
//! broadcasting every write to every writable characteristic. Characteristic
//! UUIDs are not documented, so the transport picks them by properties.
//! The reference only parses battery notifications; ANC state has no
//! documented read or ack, so ANC changes stay unconfirmed.

use headphone_driver_api::{
    AncMode as GenericAncMode, BatteryReading, BleGatt, BleService, Capabilities, Channel,
    DeviceEvent, DeviceInfo, Driver, Outgoing, Request, Session, SessionError, Transport, Uuid,
};

pub const AIROHA_SERVICE: Uuid = Uuid::from_u16(0xa101);
pub const JUXIN_SERVICE: Uuid = Uuid::from_u16(0xb611);

const AIROHA_INIT: [u8; 4] = [0x00, 0x06, 0x00, 0x00];
const JUXIN_INIT: [u8; 4] = [0x01, 0x01, 0x00, 0x00];
const AIROHA_BATTERY_REQUEST: [u8; 4] = [0x00, 0x02, 0x00, 0x00];
const JUXIN_BATTERY_REQUEST: [u8; 4] = [0x01, 0x02, 0x00, 0x00];

pub const MODEL_NAME: &str = "TOZO NC20 Pro";

fn is_nc20_pro(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(MODEL_NAME)
}

/// NC20 Pro routes Airoha commands through JuXin's master bridge. Other
/// models would address the Airoha endpoint directly.
fn requires_master_bridge(name: &str) -> bool {
    is_nc20_pro(name)
}

pub struct TozoDriver;

impl Driver for TozoDriver {
    fn id(&self) -> &'static str {
        "tozo"
    }

    fn model(&self) -> &'static str {
        MODEL_NAME
    }

    fn matches(&self, device: &DeviceInfo) -> bool {
        device.name.as_deref().is_some_and(is_nc20_pro)
    }

    fn transport(&self) -> Transport {
        Transport::Ble(BleGatt {
            name_prefixes: vec![MODEL_NAME],
            services: vec![
                BleService {
                    service: AIROHA_SERVICE,
                    write: None,
                    notify: None,
                },
                BleService {
                    service: JUXIN_SERVICE,
                    write: None,
                    notify: None,
                },
            ],
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            anc_modes: Some(vec![
                GenericAncMode::Off,
                GenericAncMode::NoiseCancelling,
                GenericAncMode::Transparency,
            ]),
            battery: Some(headphone_driver_api::BatteryCapabilities {
                left: true,
                right: true,
                case: true,
                ..Default::default()
            }),
            ..Capabilities::default()
        }
    }

    fn create_session(&self, device: &DeviceInfo) -> Box<dyn Session> {
        let bridge = device.name.as_deref().is_some_and(requires_master_bridge);
        Box::new(TozoSession::new(bridge))
    }
}

pub struct TozoSession {
    master_bridge: bool,
}

impl TozoSession {
    pub fn new(master_bridge: bool) -> Self {
        Self { master_bridge }
    }

    fn airoha_channel(&self) -> Channel {
        if self.master_bridge {
            Channel::Secondary
        } else {
            Channel::Primary
        }
    }
}

impl Session for TozoSession {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        let airoha = self.airoha_channel();
        vec![
            Outgoing {
                bytes: AIROHA_INIT.to_vec(),
                channel: airoha,
            },
            Outgoing {
                bytes: JUXIN_INIT.to_vec(),
                channel: Channel::Secondary,
            },
            Outgoing {
                bytes: AIROHA_BATTERY_REQUEST.to_vec(),
                channel: airoha,
            },
            Outgoing {
                bytes: JUXIN_BATTERY_REQUEST.to_vec(),
                channel: Channel::Secondary,
            },
        ]
    }

    fn encode(&mut self, request: Request) -> Result<Vec<Outgoing>, SessionError> {
        match request {
            Request::SetAnc { mode, .. } => {
                let bytes: Vec<u8> = match mode {
                    GenericAncMode::Off => vec![0x10, 0x04, 0x01, 0x00, 0x00],
                    GenericAncMode::NoiseCancelling => vec![0x10, 0x04, 0x01, 0x01, 0x01],
                    GenericAncMode::Transparency => vec![0x10, 0x05, 0x01, 0x01, 0x01],
                    GenericAncMode::Adaptive | GenericAncMode::Wind | GenericAncMode::Custom(_) => {
                        return Err(SessionError::Unsupported);
                    }
                };
                Ok(vec![Outgoing {
                    bytes,
                    channel: self.airoha_channel(),
                }])
            }
            Request::SetEq(_) | Request::SetGameMode(_) | Request::Find { .. } => {
                Err(SessionError::Unsupported)
            }
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent> {
        let mut events = Vec::new();
        if bytes.len() < 2 {
            return events;
        }
        match (bytes[0], bytes[1]) {
            (0x01, 0x02) => {
                if bytes.len() == 5 {
                    if bytes[3] != 0xFF && bytes[4] != 0xFF {
                        events.push(DeviceEvent::Case {
                            level: reading(bytes[3]),
                            charging: None,
                        });
                    }
                } else if bytes.len() >= 6 && bytes[3] != 0xFF && bytes[4] != 0xFF {
                    events.push(DeviceEvent::Battery {
                        left: reading(bytes[3]),
                        right: reading(bytes[4]),
                    });
                    if bytes[5] != 0xFF {
                        events.push(DeviceEvent::Case {
                            level: reading(bytes[5]),
                            charging: None,
                        });
                    }
                }
            }
            (0x00, 0x02) if bytes.len() >= 6 => {
                events.push(DeviceEvent::Battery {
                    left: reading(bytes[3] & 0x7F),
                    right: reading(bytes[4] & 0x7F),
                });
            }
            (0xAA | 0xCC, 0x01) if bytes.len() >= 6 && bytes[2] == 0x02 => {
                events.push(DeviceEvent::Battery {
                    left: reading(bytes[3] & 0x7F),
                    right: reading(bytes[4] & 0x7F),
                });
            }
            _ => {}
        }
        events
    }
}

fn reading(percent: u8) -> Option<BatteryReading> {
    if percent <= 100 {
        Some(BatteryReading::Percent(percent))
    } else {
        Some(BatteryReading::Unknown(percent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo {
            name: Some(name.to_owned()),
            service_uuids: Vec::new(),
            paired: false,
            address: Some(1),
        }
    }

    fn frames(session: &mut TozoSession) -> Vec<(Vec<u8>, Channel)> {
        session
            .initial_frames()
            .into_iter()
            .map(|frame| (frame.bytes, frame.channel))
            .collect()
    }

    #[test]
    fn matches_only_nc20_pro_and_rejects_case_and_ht3() {
        let driver = TozoDriver;
        assert!(driver.matches(&device("TOZO NC20 Pro")));
        assert!(driver.matches(&device("  tozo nc20 pro ")));
        assert!(!driver.matches(&device("TOZO NC20 Pro Box")));
        assert!(!driver.matches(&device("TOZO NC20")));
        assert!(!driver.matches(&device("TOZO HT3")));
        assert!(!driver.matches(&DeviceInfo {
            name: None,
            service_uuids: vec![AIROHA_SERVICE, JUXIN_SERVICE],
            paired: true,
            address: Some(2),
        }));
        assert!(driver.experimental());
        assert!(!driver.restores_settings());
    }

    #[test]
    fn transport_declares_both_services_without_fixed_characteristics() {
        let Transport::Ble(config) = TozoDriver.transport() else {
            panic!("expected ble");
        };
        assert_eq!(config.name_prefixes, vec![MODEL_NAME]);
        assert_eq!(config.services.len(), 2);
        assert_eq!(config.services[0].service, AIROHA_SERVICE);
        assert_eq!(config.services[1].service, JUXIN_SERVICE);
        assert!(config
            .services
            .iter()
            .all(|s| s.write.is_none() && s.notify.is_none()));
    }

    #[test]
    fn initial_frames_use_master_bridge_for_nc20_pro() {
        let mut session = TozoSession::new(true);
        let sent = frames(&mut session);
        assert_eq!(
            sent.iter().map(|(b, _)| b.clone()).collect::<Vec<_>>(),
            vec![
                AIROHA_INIT.to_vec(),
                JUXIN_INIT.to_vec(),
                AIROHA_BATTERY_REQUEST.to_vec(),
                JUXIN_BATTERY_REQUEST.to_vec(),
            ]
        );
        assert!(sent
            .iter()
            .all(|(_, channel)| *channel == Channel::Secondary));

        let mut direct = TozoSession::new(false);
        let sent = frames(&mut direct);
        assert_eq!(sent[0].1, Channel::Primary);
        assert_eq!(sent[2].1, Channel::Primary);
        assert_eq!(sent[1].1, Channel::Secondary);
        assert_eq!(sent[3].1, Channel::Secondary);
    }

    #[test]
    fn driver_session_chooses_bridge_by_model_name() {
        let bridge = TozoDriver.create_session(&device("TOZO NC20 Pro"));
        let mut bridge = bridge;
        assert_eq!(bridge.initial_frames()[0].channel, Channel::Secondary);
        let mut direct = TozoDriver.create_session(&device("Otro"));
        assert_eq!(direct.initial_frames()[0].channel, Channel::Primary);
    }

    #[test]
    fn anc_frames_match_documented_bytes() {
        let mut session = TozoSession::new(true);
        for (mode, expected) in [
            (GenericAncMode::Off, vec![0x10, 0x04, 0x01, 0x00, 0x00]),
            (
                GenericAncMode::NoiseCancelling,
                vec![0x10, 0x04, 0x01, 0x01, 0x01],
            ),
            (
                GenericAncMode::Transparency,
                vec![0x10, 0x05, 0x01, 0x01, 0x01],
            ),
        ] {
            let out = session
                .encode(Request::SetAnc {
                    mode,
                    level: Some(0x55),
                })
                .expect("supported mode");
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].bytes, expected);
            assert_eq!(out[0].channel, Channel::Secondary);
        }
        let mut direct = TozoSession::new(false);
        let out = direct
            .encode(Request::SetAnc {
                mode: GenericAncMode::Off,
                level: None,
            })
            .unwrap();
        assert_eq!(out[0].channel, Channel::Primary);
    }

    #[test]
    fn unsupported_requests_are_rejected() {
        let mut session = TozoSession::new(true);
        for mode in [
            GenericAncMode::Adaptive,
            GenericAncMode::Wind,
            GenericAncMode::Custom(4),
        ] {
            assert_eq!(
                session.encode(Request::SetAnc { mode, level: None }),
                Err(SessionError::Unsupported)
            );
        }
        assert_eq!(
            session.encode(Request::SetEq(0)),
            Err(SessionError::Unsupported)
        );
        assert_eq!(
            session.encode(Request::SetGameMode(true)),
            Err(SessionError::Unsupported)
        );
        assert_eq!(
            session.encode(Request::Find { on: true }),
            Err(SessionError::Unsupported)
        );
    }

    #[test]
    fn battery_frames_parse_left_right_and_case() {
        let mut session = TozoSession::new(true);
        assert_eq!(
            session.feed(&[0x01, 0x02, 0x00, 55, 37, 58]),
            vec![
                DeviceEvent::Battery {
                    left: Some(BatteryReading::Percent(55)),
                    right: Some(BatteryReading::Percent(37)),
                },
                DeviceEvent::Case {
                    level: Some(BatteryReading::Percent(58)),
                    charging: None,
                },
            ]
        );
        assert_eq!(
            session.feed(&[0x00, 0x02, 0x00, 0xD4, 0x25, 0x63]),
            vec![DeviceEvent::Battery {
                left: Some(BatteryReading::Percent(84)),
                right: Some(BatteryReading::Percent(37)),
            }]
        );
        for prefix in [[0xAA, 0x01, 0x02], [0xCC, 0x01, 0x02]] {
            let mut frame = prefix.to_vec();
            frame.extend_from_slice(&[0x50, 0x30, 0x00]);
            assert_eq!(
                session.feed(&frame),
                vec![DeviceEvent::Battery {
                    left: Some(BatteryReading::Percent(80)),
                    right: Some(BatteryReading::Percent(48)),
                }]
            );
        }
    }

    #[test]
    fn juxin_box_packet_reports_case_only() {
        let mut session = TozoSession::new(true);
        assert_eq!(
            session.feed(&[0x01, 0x02, 0x00, 62, 1]),
            vec![DeviceEvent::Case {
                level: Some(BatteryReading::Percent(62)),
                charging: None,
            }]
        );
    }

    #[test]
    fn invalid_and_truncated_frames_are_ignored() {
        let mut session = TozoSession::new(true);
        for frame in [
            &[][..],
            &[0x01],
            &[0x01, 0x02],
            &[0x01, 0x02, 0x00, 50],
            &[0x00, 0x02, 0x00],
            &[0x00, 0x02, 0x00, 50, 60],
            &[0xAA, 0x01],
            &[0xAA, 0x01, 0x03, 50, 60, 0],
            &[0x02, 0x02, 0x00, 50, 60, 70],
            &[0x01, 0x02, 0x00, 0xFF, 60, 70],
            &[0x01, 0x02, 0x00, 50, 0xFF, 70],
        ] {
            assert!(session.feed(frame).is_empty(), "frame {frame:02X?}");
        }
        assert_eq!(
            session.feed(&[0x00, 0x02, 0x00, 0x7F, 0x25, 0]),
            vec![DeviceEvent::Battery {
                left: Some(BatteryReading::Unknown(127)),
                right: Some(BatteryReading::Percent(37)),
            }]
        );
    }

    #[test]
    fn capabilities_cover_battery_and_three_anc_modes() {
        let capabilities = TozoDriver.capabilities();
        assert_eq!(
            capabilities.modes(),
            vec![
                GenericAncMode::Off,
                GenericAncMode::NoiseCancelling,
                GenericAncMode::Transparency
            ]
        );
        assert!(capabilities.anc_level.is_none());
        assert!(capabilities.eq_presets.is_none());
        assert!(!capabilities.game_mode && !capabilities.find_buds);
        let battery = capabilities.battery.unwrap();
        assert!(battery.left && battery.right && battery.case && !battery.case_charging);
    }
}
