//! Brand-agnostic driver, session and device matching API.
//!
//! The crate does no I/O, has no dependencies, and never asks the device for
//! state synchronously: sessions turn outgoing requests into bytes and incoming
//! bytes into events.

#![forbid(unsafe_code)]

use std::fmt;

/// A Bluetooth UUID, stored as its usual big-endian 128-bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Uuid(u128);

impl Uuid {
    pub const fn from_u128(value: u128) -> Self {
        Self(value)
    }

    /// Expands a 16-bit Bluetooth SIG UUID into the standard base UUID.
    pub const fn from_u16(value: u16) -> Self {
        Self((value as u128) << 96 | 0x0000_0000_0000_1000_8000_0080_5f9b_34fb)
    }

    pub const fn as_u128(self) -> u128 {
        self.0
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// Standard Serial Port Profile UUID.
pub const RFCOMM_SPP: Uuid = Uuid::from_u16(0x1101);

/// Generic noise-control mode exposed by every driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AncMode {
    #[default]
    Off,
    NoiseCancelling,
    Transparency,
    Adaptive,
    Wind,
    Custom(u8),
}

impl AncMode {
    /// The only three modes this app version paints.
    pub const UI_MODES: [Self; 3] = [Self::Off, Self::NoiseCancelling, Self::Transparency];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Apagado",
            Self::NoiseCancelling => "Cancelación",
            Self::Transparency => "Transparencia",
            Self::Adaptive => "Adaptativo",
            Self::Wind => "Viento",
            Self::Custom(_) => "Personalizado",
        }
    }

    pub fn is_ui_mode(self) -> bool {
        matches!(self, Self::Off | Self::NoiseCancelling | Self::Transparency)
    }
}

/// A battery value exactly as the device reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryReading {
    Percent(u8),
    InCase,
    Unknown(u8),
}

impl BatteryReading {
    pub fn percent(self) -> Option<u8> {
        match self {
            Self::Percent(value) => Some(value),
            Self::InCase | Self::Unknown(_) => None,
        }
    }

    pub fn raw(self) -> u8 {
        match self {
            Self::Percent(value) => value,
            Self::InCase => 0,
            Self::Unknown(value) => value,
        }
    }
}

/// What the device reports after a notification or response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    GlobalBattery(u8),
    LidOpen(bool),
    AncControl(bool),
    Battery {
        left: Option<BatteryReading>,
        right: Option<BatteryReading>,
    },
    Case {
        level: Option<BatteryReading>,
        charging: Option<bool>,
    },
    Anc(AncMode),
    Eq(u8),
    GameMode(bool),
    Identity([u8; 6]),
}

/// Icon family a driver can request for an equalizer preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqIcon {
    Bars,
    Wave,
    Microphone,
    Sparkle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqPreset {
    pub id: u8,
    pub name: &'static str,
    pub hint: &'static str,
    pub icon: EqIcon,
    pub curve: [f32; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AncLevelRange {
    pub min: u8,
    pub max: u8,
    pub default: u8,
}

/// Everything the UI needs to decide which controls to paint.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Capabilities {
    pub anc_modes: Option<Vec<AncMode>>,
    pub anc_level: Option<AncLevelRange>,
    pub eq_presets: Option<Vec<EqPreset>>,
    pub game_mode: bool,
    pub find_buds: bool,
    pub battery: Option<BatteryCapabilities>,
}

impl Capabilities {
    pub fn modes(&self) -> &[AncMode] {
        self.anc_modes.as_deref().unwrap_or_default()
    }

    pub fn presets(&self) -> &[EqPreset] {
        self.eq_presets.as_deref().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatteryCapabilities {
    pub left: bool,
    pub right: bool,
    pub case: bool,
    pub global: bool,
    pub case_charging: bool,
}

/// One BLE GATT service endpoint.
///
/// `write` and `notify` are `None` when the driver does not know the exact
/// characteristic UUID and the transport should pick the first matching one in
/// that service by its properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleService {
    pub service: Uuid,
    pub write: Option<Uuid>,
    pub notify: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleGatt {
    /// Advertised name prefixes used as the scan filter.
    pub name_prefixes: Vec<&'static str>,
    /// Endpoint order: index 0 is [`Channel::Primary`], index 1 is
    /// [`Channel::Secondary`].
    pub services: Vec<BleService>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    Ble(BleGatt),
    Rfcomm { service: Uuid },
}

impl Transport {
    pub fn is_rfcomm(&self) -> bool {
        matches!(self, Self::Rfcomm { .. })
    }
}

/// A discovered or enumerated device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: Option<String>,
    pub service_uuids: Vec<Uuid>,
    pub paired: bool,
    pub address: Option<u64>,
}

impl DeviceInfo {
    /// Stable part of the settings key for this device.
    pub fn key(&self) -> String {
        if let Some(address) = self.address {
            format!("{address:012x}")
        } else {
            self.name
                .as_deref()
                .unwrap_or("desconocido")
                .trim()
                .to_lowercase()
        }
    }

    pub fn name_matches_prefix(&self, prefix: &str) -> bool {
        self.name.as_deref().is_some_and(|name| {
            name.trim()
                .to_ascii_lowercase()
                .starts_with(&prefix.trim().to_ascii_lowercase())
        })
    }
}

/// Which endpoint a session wants a frame written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub bytes: Vec<u8>,
    pub channel: Channel,
}

impl Outgoing {
    pub fn primary(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            channel: Channel::Primary,
        }
    }
}

/// Generic requests encoded by a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    SetAnc { mode: AncMode, level: Option<u8> },
    SetEq(u8),
    SetGameMode(bool),
    Find { on: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionError {
    Unsupported,
    InvalidRequest,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("unsupported request"),
            Self::InvalidRequest => f.write_str("invalid request"),
        }
    }
}

impl std::error::Error for SessionError {}

/// Pure state machine for one device: no I/O, no blocking queries.
pub trait Session: Send {
    /// Frames written right after connecting, before any user action.
    fn initial_frames(&mut self) -> Vec<Outgoing>;

    fn encode(&mut self, request: Request) -> Result<Vec<Outgoing>, SessionError>;

    /// Feed received bytes. BLE sessions get one notification per call; RFCOMM
    /// sessions must reassemble split or glued frames.
    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent>;
}

/// One brand/model driver.
pub trait Driver: Send + Sync {
    fn id(&self) -> &'static str;

    /// Human model name shown in the UI.
    fn model(&self) -> &'static str;

    fn experimental(&self) -> bool {
        true
    }

    /// Whether the app pushes saved ANC, level, EQ and game values right after
    /// connecting, instead of only reading the device's own state.
    fn restores_settings(&self) -> bool {
        false
    }

    fn matches(&self, device: &DeviceInfo) -> bool;

    fn transport(&self) -> Transport;

    fn capabilities(&self) -> Capabilities;

    fn requires_response(&self) -> bool {
        false
    }

    fn create_session(&self, device: &DeviceInfo) -> Box<dyn Session>;
}

/// Drivers in registration order. On ties, the first registered driver wins.
pub struct DriverRegistry {
    drivers: Vec<Box<dyn Driver>>,
}

impl Default for DriverRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DriverRegistry {
    pub fn new() -> Self {
        Self {
            drivers: Vec::new(),
        }
    }

    pub fn register(&mut self, driver: Box<dyn Driver>) {
        self.drivers.push(driver);
    }

    /// Resolves the first matching driver. An unpaired RFCOMM device is never
    /// offered, because Windows only lets paired devices open RFCOMM sessions.
    pub fn resolve(&self, device: &DeviceInfo) -> Option<&dyn Driver> {
        self.drivers
            .iter()
            .map(|driver| driver.as_ref())
            .find(|driver| {
                driver.matches(device) && !(driver.transport().is_rfcomm() && !device.paired)
            })
    }

    pub fn drivers(&self) -> impl Iterator<Item = &dyn Driver> {
        self.drivers.iter().map(|driver| driver.as_ref())
    }

    pub fn is_empty(&self) -> bool {
        self.drivers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Stub {
        id: &'static str,
        transport: Transport,
    }

    impl Driver for Stub {
        fn id(&self) -> &'static str {
            self.id
        }

        fn model(&self) -> &'static str {
            self.id
        }

        fn matches(&self, device: &DeviceInfo) -> bool {
            device.name.as_deref() == Some("Tie Model")
        }

        fn transport(&self) -> Transport {
            self.transport.clone()
        }

        fn capabilities(&self) -> Capabilities {
            Capabilities {
                anc_modes: Some(vec![AncMode::Off]),
                ..Capabilities::default()
            }
        }

        fn create_session(&self, _device: &DeviceInfo) -> Box<dyn Session> {
            Box::new(EmptySession)
        }
    }

    struct EmptySession;

    impl Session for EmptySession {
        fn initial_frames(&mut self) -> Vec<Outgoing> {
            Vec::new()
        }

        fn encode(&mut self, _request: Request) -> Result<Vec<Outgoing>, SessionError> {
            Err(SessionError::Unsupported)
        }

        fn feed(&mut self, _bytes: &[u8]) -> Vec<DeviceEvent> {
            Vec::new()
        }
    }

    fn ble() -> Transport {
        Transport::Ble(BleGatt {
            name_prefixes: vec!["Tie Model"],
            services: Vec::new(),
        })
    }

    fn device() -> DeviceInfo {
        DeviceInfo {
            name: Some("Tie Model".to_owned()),
            service_uuids: Vec::new(),
            paired: true,
            address: Some(1),
        }
    }

    #[test]
    fn zero_matches_resolve_to_none() {
        let registry = DriverRegistry::new();
        assert!(registry.resolve(&device()).is_none());
    }

    #[test]
    fn one_match_resolves_to_that_driver() {
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(Stub {
            id: "only",
            transport: ble(),
        }));
        assert_eq!(registry.resolve(&device()).map(Driver::id), Some("only"));
    }

    #[test]
    fn ties_are_broken_by_registration_order() {
        let mut first = DriverRegistry::new();
        first.register(Box::new(Stub {
            id: "first",
            transport: ble(),
        }));
        first.register(Box::new(Stub {
            id: "second",
            transport: ble(),
        }));
        assert_eq!(first.resolve(&device()).map(Driver::id), Some("first"));

        let mut reversed = DriverRegistry::new();
        reversed.register(Box::new(Stub {
            id: "second",
            transport: ble(),
        }));
        reversed.register(Box::new(Stub {
            id: "first",
            transport: ble(),
        }));
        assert_eq!(reversed.resolve(&device()).map(Driver::id), Some("second"));
    }

    #[test]
    fn unpaired_rfcomm_is_not_offered() {
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(Stub {
            id: "serial",
            transport: Transport::Rfcomm {
                service: RFCOMM_SPP,
            },
        }));
        let mut device = device();
        device.paired = false;
        assert!(registry.resolve(&device).is_none());
        device.paired = true;
        assert_eq!(registry.resolve(&device).map(Driver::id), Some("serial"));
    }

    #[test]
    fn unpaired_ble_is_offered() {
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(Stub {
            id: "ble",
            transport: ble(),
        }));
        let mut device = device();
        device.paired = false;
        assert_eq!(registry.resolve(&device).map(Driver::id), Some("ble"));
    }

    #[test]
    fn ble_services_preserve_endpoint_order() {
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(Stub {
            id: "multi",
            transport: Transport::Ble(BleGatt {
                name_prefixes: vec!["Tie Model"],
                services: vec![
                    BleService {
                        service: Uuid::from_u16(0xa101),
                        write: None,
                        notify: None,
                    },
                    BleService {
                        service: Uuid::from_u16(0xb611),
                        write: None,
                        notify: None,
                    },
                ],
            }),
        }));
        let Transport::Ble(config) = registry.drivers().next().unwrap().transport() else {
            panic!("expected ble");
        };
        assert_eq!(config.services[0].service, Uuid::from_u16(0xa101));
        assert_eq!(config.services[1].service, Uuid::from_u16(0xb611));
    }

    #[test]
    fn uuid_16_bit_expansion_uses_bluetooth_base() {
        assert_eq!(
            Uuid::from_u16(0x1101).as_u128(),
            0x0000_1101_0000_1000_8000_0080_5f9b_34fb
        );
    }
}
