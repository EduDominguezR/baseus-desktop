//! Adapts the existing Baseus protocol to the generic driver API.
//!
//! The bytes are unchanged: every conversion goes through the same
//! [`Command`], [`Frame`] and [`Bp1ProAnc`] types as before.

use headphone_driver_api::{
    AncLevelRange, AncMode as GenericAncMode, BatteryReading, BleGatt, BleService, Capabilities,
    DeviceEvent as GenericEvent, DeviceInfo, Driver, EqIcon, EqPreset as GenericEqPreset, Outgoing,
    Request, Session, SessionError, Transport, Uuid,
};

use crate::{
    AncMode, BatteryLevel, Bp1ProAnc, Command, DeviceEvent, EqPreset, Frame, Side,
    ANC_DEFAULT_LEVEL, ANC_MAX_LEVEL, ANC_MIN_LEVEL,
};

pub const SERVICE_UUID: Uuid = Uuid::from_u128(0x5352_7aa4_29f7_ae11_4e74_9973_3478_2568);
pub const WRITE_UUID: Uuid = Uuid::from_u128(0xee68_4b1a_1e9b_ed3e_ee55_f894_667e_92ac);
pub const NOTIFY_UUID: Uuid = Uuid::from_u128(0x654b_749c_e37f_ae1f_ebab_40ca_133e_3690);

pub struct BaseusDriver;

impl Driver for BaseusDriver {
    fn id(&self) -> &'static str {
        "baseus"
    }

    fn model(&self) -> &'static str {
        "Bass BP1 Pro ANC"
    }

    fn experimental(&self) -> bool {
        false
    }

    fn restores_settings(&self) -> bool {
        true
    }

    fn matches(&self, device: &DeviceInfo) -> bool {
        let by_name = device.name.as_deref().is_some_and(|name| {
            let name = name.trim();
            name.eq_ignore_ascii_case("Bass BP1 Pro")
                || name.eq_ignore_ascii_case("Bass BP1 Pro ANC")
        });
        let by_service = device.service_uuids.contains(&SERVICE_UUID);
        by_name || by_service
    }

    fn transport(&self) -> Transport {
        Transport::Ble(BleGatt {
            name_prefixes: vec!["Bass BP1 Pro"],
            services: vec![BleService {
                service: SERVICE_UUID,
                write: Some(WRITE_UUID),
                notify: Some(NOTIFY_UUID),
            }],
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            anc_modes: Some(vec![
                GenericAncMode::Off,
                GenericAncMode::NoiseCancelling,
                GenericAncMode::Transparency,
            ]),
            anc_level: Some(AncLevelRange {
                min: ANC_MIN_LEVEL,
                max: ANC_MAX_LEVEL,
                default: ANC_DEFAULT_LEVEL,
            }),
            eq_presets: Some(eq_presets()),
            game_mode: true,
            find_buds: true,
            battery: Some(headphone_driver_api::BatteryCapabilities {
                left: true,
                right: true,
                case: true,
                case_charging: true,
                ..Default::default()
            }),
        }
    }

    fn create_session(&self, _device: &DeviceInfo) -> Box<dyn Session> {
        Box::new(BaseusSession::default())
    }
}

fn eq_presets() -> Vec<GenericEqPreset> {
    EqPreset::ALL
        .into_iter()
        .map(|preset| {
            let (hint, icon, curve) = match preset {
                EqPreset::Balanced => (
                    "Para todo",
                    EqIcon::Bars,
                    [0.48, 0.5, 0.52, 0.5, 0.5, 0.52, 0.5, 0.48],
                ),
                EqPreset::BassBoost => (
                    "Más graves",
                    EqIcon::Wave,
                    [0.92, 0.86, 0.62, 0.44, 0.38, 0.42, 0.5, 0.56],
                ),
                EqPreset::Voice => (
                    "Voces claras",
                    EqIcon::Microphone,
                    [0.3, 0.34, 0.58, 0.84, 0.9, 0.68, 0.5, 0.42],
                ),
                EqPreset::Clear => (
                    "Más detalle",
                    EqIcon::Sparkle,
                    [0.42, 0.36, 0.4, 0.5, 0.62, 0.84, 0.94, 0.9],
                ),
            };
            GenericEqPreset {
                id: preset.to_byte(),
                name: preset.label(),
                hint,
                icon,
                curve,
            }
        })
        .collect()
}

/// Converts a Baseus mode into the generic one.
impl From<AncMode> for GenericAncMode {
    fn from(mode: AncMode) -> Self {
        match mode {
            AncMode::Off => Self::Off,
            AncMode::Anc => Self::NoiseCancelling,
            AncMode::Transparency => Self::Transparency,
        }
    }
}

/// Converts a generic mode supported by the Baseus firmware.
impl TryFrom<GenericAncMode> for AncMode {
    type Error = SessionError;

    fn try_from(mode: GenericAncMode) -> Result<Self, Self::Error> {
        match mode {
            GenericAncMode::Off => Ok(Self::Off),
            GenericAncMode::NoiseCancelling => Ok(Self::Anc),
            GenericAncMode::Transparency => Ok(Self::Transparency),
            GenericAncMode::Adaptive | GenericAncMode::Wind | GenericAncMode::Custom(_) => {
                Err(SessionError::Unsupported)
            }
        }
    }
}

impl From<BatteryLevel> for BatteryReading {
    fn from(level: BatteryLevel) -> Self {
        match level {
            BatteryLevel::Level(percent) => Self::Percent(percent),
            BatteryLevel::InCase => Self::InCase,
            BatteryLevel::Unknown(raw) => Self::Unknown(raw),
        }
    }
}

/// Converts a decoded Baseus event into the generic event.
impl From<DeviceEvent> for GenericEvent {
    fn from(event: DeviceEvent) -> Self {
        match event {
            DeviceEvent::Battery(state) => Self::Battery {
                left: Some(state.left.into()),
                right: Some(state.right.into()),
            },
            DeviceEvent::Case(state) => Self::Case {
                level: Some(state.case.into()),
                charging: Some(state.case_charging),
            },
            DeviceEvent::Anc(mode) => Self::Anc(mode.into()),
            DeviceEvent::GameMode(on) => Self::GameMode(on),
            DeviceEvent::Eq(preset) => Self::Eq(preset.to_byte()),
            DeviceEvent::Identity(mac) => Self::Identity(mac),
        }
    }
}

#[derive(Default)]
pub struct BaseusSession {
    last_anc: Option<AncMode>,
}

impl Session for BaseusSession {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        vec![
            Outgoing::primary(Command::Handshake.encode()),
            Outgoing::primary(Command::QueryEq.encode()),
        ]
    }

    fn encode(&mut self, request: Request) -> Result<Vec<Outgoing>, SessionError> {
        let frames = match request {
            Request::SetAnc { mode, level } => {
                let mode = AncMode::try_from(mode)?;
                self.last_anc = Some(mode);
                let level = level.unwrap_or(ANC_DEFAULT_LEVEL);
                vec![Outgoing::primary(Command::SetAnc { mode, level }.encode())]
            }
            Request::SetEq(id) => {
                let preset = EqPreset::from_byte(id).ok_or(SessionError::InvalidRequest)?;
                vec![Outgoing::primary(Command::SetEq(preset).encode())]
            }
            Request::SetGameMode(on) => vec![Outgoing::primary(Command::SetGameMode(on).encode())],
            Request::Find { on } => [Side::Left, Side::Right]
                .into_iter()
                .map(|side| Outgoing::primary(Command::FindEarbuds { side, on }.encode()))
                .collect(),
        };
        Ok(frames)
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<GenericEvent> {
        let Ok(frame) = Frame::decode_notification(bytes) else {
            return Vec::new();
        };
        let decoded = if frame.cmd == 0x34 {
            Some(DeviceEvent::Anc(Bp1ProAnc::resolve_anc_ack(
                &frame.payload,
                self.last_anc,
            )))
        } else {
            Bp1ProAnc::decode(&frame).ok()
        };
        decoded.into_iter().map(Into::into).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(request: Request) -> Vec<Vec<u8>> {
        BaseusSession::default()
            .encode(request)
            .unwrap()
            .into_iter()
            .map(|frame| frame.bytes)
            .collect()
    }

    #[test]
    fn initial_frames_match_the_captures() {
        let frames: Vec<_> = BaseusSession::default()
            .initial_frames()
            .into_iter()
            .map(|frame| frame.bytes)
            .collect();
        assert_eq!(frames, vec![vec![0xBA, 0x05, 0x00], vec![0xBA, 0x42]]);
    }

    #[test]
    fn generic_requests_produce_the_baseline_bytes() {
        assert_eq!(
            encoded(Request::SetAnc {
                mode: GenericAncMode::Off,
                level: Some(0x68),
            }),
            vec![vec![0xBA, 0x34, 0x00, 0xFF]]
        );
        assert_eq!(
            encoded(Request::SetAnc {
                mode: GenericAncMode::NoiseCancelling,
                level: Some(0x68),
            }),
            vec![vec![0xBA, 0x34, 0x01, 0x68]]
        );
        assert_eq!(
            encoded(Request::SetAnc {
                mode: GenericAncMode::Transparency,
                level: Some(0x10),
            }),
            vec![vec![0xBA, 0x34, 0x02, 0xFF]]
        );
        assert_eq!(
            encoded(Request::SetAnc {
                mode: GenericAncMode::NoiseCancelling,
                level: None,
            }),
            vec![vec![0xBA, 0x34, 0x01, ANC_DEFAULT_LEVEL]]
        );
        assert_eq!(encoded(Request::SetEq(0)), vec![vec![0xBA, 0x43, 0x00]]);
        assert_eq!(encoded(Request::SetEq(3)), vec![vec![0xBA, 0x43, 0x03]]);
        assert_eq!(
            encoded(Request::SetGameMode(true)),
            vec![vec![0xBA, 0x24, 0x01]]
        );
        assert_eq!(
            encoded(Request::Find { on: true }),
            vec![vec![0xBA, 0x10, 0x00, 0x01], vec![0xBA, 0x10, 0x01, 0x01]]
        );
        assert_eq!(
            encoded(Request::Find { on: false }),
            vec![vec![0xBA, 0x10, 0x00, 0x00], vec![0xBA, 0x10, 0x01, 0x00]]
        );
    }

    #[test]
    fn unsupported_generic_modes_are_rejected() {
        for mode in [
            GenericAncMode::Adaptive,
            GenericAncMode::Wind,
            GenericAncMode::Custom(7),
        ] {
            assert_eq!(
                BaseusSession::default().encode(Request::SetAnc { mode, level: None }),
                Err(SessionError::Unsupported)
            );
        }
        assert_eq!(
            BaseusSession::default().encode(Request::SetEq(9)),
            Err(SessionError::InvalidRequest)
        );
    }

    #[test]
    fn feed_converts_battery_case_anc_eq_and_game_events() {
        let mut session = BaseusSession::default();
        assert_eq!(
            session.feed(&[0xAA, 0x02, 0x64, 0x00, 0x5A, 0x01]),
            vec![GenericEvent::Battery {
                left: Some(BatteryReading::Percent(100)),
                right: Some(BatteryReading::Percent(90)),
            }]
        );
        assert_eq!(
            session.feed(&[0xAA, 0x02, 0x00, 0x00, 0xE4, 0x01]),
            vec![GenericEvent::Battery {
                left: Some(BatteryReading::InCase),
                right: Some(BatteryReading::Unknown(0xE4)),
            }]
        );
        assert_eq!(
            session.feed(&[0xAA, 0x27, 0x32, 0x01]),
            vec![GenericEvent::Case {
                level: Some(BatteryReading::Percent(50)),
                charging: Some(true),
            }]
        );
        assert_eq!(
            session.feed(&[0xAA, 0x32, 0x02, 0xFF]),
            vec![GenericEvent::Anc(GenericAncMode::Transparency)]
        );
        assert_eq!(session.feed(&[0xAA, 0x43, 0x01]), vec![GenericEvent::Eq(1)]);
        assert_eq!(
            session.feed(&[0xAA, 0x23, 0x01]),
            vec![GenericEvent::GameMode(true)]
        );
    }

    #[test]
    fn anc_ack_uses_the_last_commanded_mode() {
        let mut session = BaseusSession::default();
        session
            .encode(Request::SetAnc {
                mode: GenericAncMode::Transparency,
                level: None,
            })
            .unwrap();
        assert_eq!(
            session.feed(&[0xAA, 0x34, 0x01]),
            vec![GenericEvent::Anc(GenericAncMode::Transparency)]
        );
        assert_eq!(
            session.feed(&[0xAA, 0x34, 0x00]),
            vec![GenericEvent::Anc(GenericAncMode::Off)]
        );
    }

    #[test]
    fn invalid_and_truncated_frames_are_ignored() {
        let mut session = BaseusSession::default();
        assert!(session.feed(&[0x00, 0x34, 0x01]).is_empty());
        assert!(session.feed(&[]).is_empty());
        assert!(session.feed(&[0xAA]).is_empty());
        assert!(session.feed(&[0xAA, 0x02, 0x64]).is_empty());
        assert!(session.feed(&[0xAA, 0x30, 0x00]).is_empty());
    }

    #[test]
    fn driver_matches_name_or_service_and_declares_fixed_gatt() {
        let driver = BaseusDriver;
        assert!(driver.matches(&DeviceInfo {
            name: Some("Bass BP1 Pro".to_owned()),
            service_uuids: Vec::new(),
            paired: false,
            address: None,
        }));
        assert!(driver.matches(&DeviceInfo {
            name: None,
            service_uuids: vec![SERVICE_UUID],
            paired: false,
            address: None,
        }));
        assert!(!driver.matches(&DeviceInfo {
            name: Some("TOZO NC20 Pro".to_owned()),
            service_uuids: Vec::new(),
            paired: true,
            address: None,
        }));
        let Transport::Ble(config) = driver.transport() else {
            panic!("expected BLE");
        };
        assert_eq!(config.services.len(), 1);
        assert_eq!(config.services[0].write, Some(WRITE_UUID));
        assert_eq!(config.services[0].notify, Some(NOTIFY_UUID));
    }

    #[test]
    fn capabilities_expose_the_four_original_presets_and_three_modes() {
        let capabilities = BaseusDriver.capabilities();
        assert_eq!(
            capabilities.modes(),
            vec![
                GenericAncMode::Off,
                GenericAncMode::NoiseCancelling,
                GenericAncMode::Transparency
            ]
        );
        assert_eq!(
            capabilities.anc_level,
            Some(AncLevelRange {
                min: ANC_MIN_LEVEL,
                max: ANC_MAX_LEVEL,
                default: ANC_DEFAULT_LEVEL,
            })
        );
        let names: Vec<_> = capabilities
            .presets()
            .iter()
            .map(|preset| preset.name)
            .collect();
        assert_eq!(names, ["Equilibrado", "Graves", "Voz", "Claro"]);
        assert!(capabilities.game_mode && capabilities.find_buds);
        let battery = capabilities.battery.unwrap();
        assert!(battery.left && battery.right && battery.case && battery.case_charging);
    }
}
