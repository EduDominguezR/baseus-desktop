//! Simulated earbuds: same request channel, same events, no radio.
//!
//! Enabled with `--mock` so the UI can be exercised and measured on a machine
//! without the hardware. It is brand-agnostic: it reads the first registered
//! driver's capabilities and answers generic requests, so every driver shares
//! this one simulator.

use std::sync::Arc;
use std::time::Duration;

use headphone_driver_api::{
    AncMode, BatteryReading, Capabilities, DeviceEvent, DeviceInfo, Driver, DriverRegistry,
    Request as DriverRequest, Transport,
};

use crate::{AudioFamily, Event, Request, Worker};

pub fn spawn_mock(
    events: tokio::sync::mpsc::UnboundedSender<Event>,
    registry: Arc<DriverRegistry>,
    profile: &str,
) -> Worker {
    let (requests, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let profile_startup = profile == "audio-startup";
    #[cfg(feature = "airpods")]
    let original_fixture = profile == "airpods";
    let read_only = match profile {
        "battery" => Some(("Audífonos simulados", Some(84))),
        "audio" | "audio-startup" => Some(("Audífonos simulados", None)),
        #[cfg(feature = "redmi")]
        "redmi" => Some(("Redmi Buds 6 Lite", Some(84))),
        #[cfg(feature = "airpods")]
        "airpods" => Some(("AirPods Pro 2", None)),
        #[cfg(feature = "airpods")]
        "clone" => Some(("AirPods Pro", Some(76))),
        #[cfg(feature = "generic-mock-profiles")]
        "generic" => Some(("Audífonos genéricos", Some(68))),
        #[cfg(feature = "generic-mock-profiles")]
        "jieli" => Some(("QCY T13 ANC", Some(84))),
        #[cfg(feature = "generic-mock-profiles")]
        "gaia" => Some(("SoundPEATS Air3 Pro", Some(84))),
        #[cfg(feature = "generic-mock-profiles")]
        "airoha" => Some(("WF-C700N", Some(84))),
        #[cfg(feature = "generic-mock-profiles")]
        "oppo" => Some(("OnePlus Buds 4", Some(84))),
        #[cfg(feature = "generic-mock-profiles")]
        "huawei" => Some(("HUAWEI FreeBuds 4i", Some(84))),
        _ => None,
    };

    let thread = std::thread::Builder::new()
        .name("headphones-mock".to_owned())
        .spawn(move || {
            if let Some((name, level)) = read_only {
                let connect = |initial: bool| {
                    let _ = events.send(Event::Scanning);
                    std::thread::sleep(Duration::from_millis(600));
                    let info = DeviceInfo {
                        name: Some(name.to_owned()),
                        address: Some(0xA1B2C3D4E5F6),
                        ..unknown_device()
                    };
                    let family = AudioFamily::classify(&info);
                    #[cfg(feature = "airpods")]
                    let family = if original_fixture {
                        AudioFamily::AirPods
                    } else {
                        family
                    };
                    if profile_startup {
                        let _ = events.send(Event::WindowsAudio(Some((info, false))));
                        let _ = events.send(Event::NotFound);
                        return;
                    }
                    if initial {
                        notice(&events, &info, family);
                    }
                    let _ = events.send(Event::AudioConnected(info, family));
                    if let Some(level) = level {
                        let _ = events.send(Event::Device(DeviceEvent::GlobalBattery(level)));
                    }
                    #[cfg(feature = "airpods")]
                    if family == AudioFamily::AirPods {
                        let telemetry = crate::airpods::Proximity {
                            left: Some(BatteryReading::Percent(80)),
                            right: Some(BatteryReading::Percent(90)),
                            case: Some(BatteryReading::Percent(70)),
                            charging: false,
                            lid_open: true,
                        };
                        for event in telemetry.events() {
                            let _ = events.send(Event::Device(event));
                        }
                    }
                };
                connect(true);
                while let Some(request) = rx.blocking_recv() {
                    if request == Request::Rescan {
                        connect(false);
                    }
                }
                return;
            }
            let Some((device, capabilities)) = simulated_device(&registry) else {
                let _ = events.send(Event::Scanning);
                let _ = events.send(Event::NotFound);
                while rx.blocking_recv().is_some() {}
                return;
            };
            let mut state = MockState::new(&capabilities);
            let _ = events.send(Event::Scanning);
            std::thread::sleep(Duration::from_millis(600));
            notice(&events, &device, AudioFamily::Standard);
            let _ = events.send(Event::Connected(device));
            for event in state.snapshot(&capabilities) {
                let _ = events.send(Event::Device(event));
            }

            loop {
                let Some(request) = rx.blocking_recv() else {
                    return;
                };
                match request {
                    Request::Rescan => {
                        let _ = events.send(Event::Scanning);
                        std::thread::sleep(Duration::from_millis(400));
                        let _ = events.send(Event::Connected(
                            simulated_device(&registry)
                                .map(|(device, _)| device)
                                .unwrap_or_else(unknown_device),
                        ));
                        for event in state.snapshot(&capabilities) {
                            let _ = events.send(Event::Device(event));
                        }
                    }
                    Request::Send(command) => {
                        // Real writes take a few tens of milliseconds; the delay
                        // keeps the loading affordances honest in mock runs.
                        std::thread::sleep(Duration::from_millis(40));
                        for event in state.apply(command, &capabilities) {
                            let _ = events.send(Event::Device(event));
                        }
                    }
                    // The simulated buds have no buzzer; the requests are accepted
                    // so the UI path is identical.
                    Request::FindFor(_) | Request::StopFind => {}
                }
            }
        })
        .expect("mock thread");

    Worker {
        requests,
        background: None,
        thread: Some(thread),
    }
}

fn notice(
    events: &tokio::sync::mpsc::UnboundedSender<Event>,
    info: &DeviceInfo,
    family: AudioFamily,
) {
    #[cfg(feature = "connection-events")]
    if let (Some(address), Some(name)) = (info.address, info.name.clone()) {
        let _ = events.send(Event::DeviceConnected {
            name,
            address,
            family,
            battery: None,
            anc_mode: None,
            first_pairing: false,
            headphones: false,
        });
    }
    let _ = (events, info, family);
}

/// Picks the first registered driver and builds a device that resolves to it.
fn simulated_device(registry: &DriverRegistry) -> Option<(DeviceInfo, Capabilities)> {
    let driver = registry.drivers().next()?;
    let (service_uuids, name) = match driver.transport() {
        Transport::Ble(config) => (
            config
                .services
                .iter()
                .map(|service| service.service)
                .collect(),
            driver.model().to_owned(),
        ),
        Transport::Rfcomm { service } => (vec![service], driver.model().to_owned()),
    };
    let device = DeviceInfo {
        name: Some(name),
        service_uuids,
        paired: true,
        address: Some(0xA1B2C3D4E5F6),
    };
    if registry.resolve(&device).map(Driver::id) == Some(driver.id()) {
        return Some((device, driver.capabilities()));
    }
    // Model names and match rules do not always agree; fall back to the first
    // prefix advertised by the transport if the driver accepts it.
    let fallback_name = match driver.transport() {
        Transport::Ble(config) => config.name_prefixes.first().copied(),
        Transport::Rfcomm { .. } => None,
    };
    if let Some(prefix) = fallback_name {
        let device = DeviceInfo {
            name: Some(prefix.to_owned()),
            ..device
        };
        if registry.resolve(&device).map(Driver::id) == Some(driver.id()) {
            return Some((device, driver.capabilities()));
        }
    }
    None
}

fn unknown_device() -> DeviceInfo {
    DeviceInfo {
        name: None,
        service_uuids: Vec::new(),
        paired: false,
        address: None,
    }
}

struct MockState {
    anc: AncMode,
    level: u8,
    game: bool,
    eq: u8,
    battery_left: BatteryReading,
    battery_right: BatteryReading,
    battery_case: BatteryReading,
    case_charging: bool,
}

impl MockState {
    fn new(capabilities: &Capabilities) -> Self {
        Self {
            anc: capabilities
                .modes()
                .first()
                .copied()
                .unwrap_or(AncMode::Off),
            level: capabilities
                .anc_level
                .map(|range| range.default)
                .unwrap_or(0x68),
            game: false,
            eq: capabilities
                .presets()
                .first()
                .map(|preset| preset.id)
                .unwrap_or(0),
            battery_left: BatteryReading::Percent(84),
            battery_right: BatteryReading::Percent(79),
            battery_case: BatteryReading::Percent(62),
            case_charging: false,
        }
    }

    fn snapshot(&self, capabilities: &Capabilities) -> Vec<DeviceEvent> {
        let mut events = Vec::new();
        let battery = capabilities.battery.unwrap_or_default();
        if battery.left || battery.right {
            events.push(DeviceEvent::Battery {
                left: battery.left.then_some(self.battery_left),
                right: battery.right.then_some(self.battery_right),
            });
        }
        if battery.case {
            events.push(DeviceEvent::Case {
                level: Some(self.battery_case),
                charging: battery.case_charging.then_some(self.case_charging),
            });
        }
        if !capabilities.modes().is_empty() {
            events.push(DeviceEvent::Anc(self.anc));
        }
        if capabilities.game_mode {
            events.push(DeviceEvent::GameMode(self.game));
        }
        if !capabilities.presets().is_empty() {
            events.push(DeviceEvent::Eq(self.eq));
        }
        events
    }

    fn apply(&mut self, request: DriverRequest, capabilities: &Capabilities) -> Vec<DeviceEvent> {
        match request {
            DriverRequest::SetAnc { mode, level } => {
                if !capabilities.modes().contains(&mode) {
                    return Vec::new();
                }
                self.anc = mode;
                if let Some(level) = level {
                    if capabilities.anc_level.is_some() {
                        self.level = level;
                    }
                }
                vec![DeviceEvent::Anc(mode)]
            }
            DriverRequest::SetEq(id) => {
                if !capabilities.presets().iter().any(|preset| preset.id == id) {
                    return Vec::new();
                }
                self.eq = id;
                vec![DeviceEvent::Eq(id)]
            }
            DriverRequest::SetGameMode(on) => {
                if !capabilities.game_mode {
                    return Vec::new();
                }
                self.game = on;
                vec![DeviceEvent::GameMode(on)]
            }
            DriverRequest::Find { .. } => Vec::new(),
        }
    }
}
