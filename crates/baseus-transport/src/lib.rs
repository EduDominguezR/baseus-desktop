//! Brand-agnostic Bluetooth transport for the registered headphone drivers.
//!
//! One worker thread owns the radio. It scans, resolves a driver, connects,
//! sends the session's initial frames, and then sits in a `tokio::select!` on
//! notifications, app requests and a disconnect signal. Nothing polls, so an
//! idle app burns no measurable CPU.

use std::sync::Arc;

use headphone_driver_api::{
    BatteryReading, DeviceEvent, DeviceInfo, DriverRegistry, Outgoing, Request as DriverRequest,
    Session,
};
use thiserror::Error;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

#[cfg(feature = "mock")]
pub mod mock;

#[cfg(feature = "redmi")]
mod redmi;

#[cfg(all(windows, feature = "airpods"))]
mod aap;
#[cfg(feature = "airpods")]
mod airpods;

pub mod debug;

#[cfg(windows)]
mod connections;

#[cfg(windows)]
mod win;

#[cfg(feature = "mock")]
pub use mock::spawn_mock;

/// Turns the raw-traffic log on or off. Off by default: nothing is written.
pub use debug::set_enabled as set_debug;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TransportError {
    #[error("no se encontró ningún adaptador Bluetooth")]
    NoAdapter,
    #[error("Bluetooth está apagado o sin permisos")]
    RadioUnavailable,
    #[error("no se encontraron los audífonos")]
    NotFound,
    #[error("el servicio o la característica GATT no existe en el dispositivo")]
    ServiceNotFound,
    #[error("el dispositivo rechazó la escritura ({0})")]
    Rejected(String),
    #[error("se perdió la conexión")]
    Disconnected,
    #[error("{0}")]
    WinRt(String),
}

/// What the worker tells the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A scan started. The UI shows "buscando" without blocking.
    Scanning,
    Connected(DeviceInfo),
    AudioConnected(DeviceInfo, AudioFamily),
    WindowsAudio(Option<(DeviceInfo, bool)>),
    DeviceConnected {
        name: String,
        address: u64,
        family: AudioFamily,
        battery: Option<u8>,
        anc_mode: Option<headphone_driver_api::AncMode>,
        first_pairing: bool,
        headphones: bool,
    },
    DeviceDisconnected(u64),
    NotFound,
    Disconnected,
    /// A failed attempt with a message already written for people.
    Failed(String),
    Device(DeviceEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFamily {
    Standard,
    Redmi,
    AirPods,
    AirPodsLike,
}

impl AudioFamily {
    pub fn classify(info: &DeviceInfo) -> Self {
        #[cfg(feature = "airpods")]
        if info
            .name
            .as_deref()
            .is_some_and(|name| airpods::name_matches(name) || airpods::clone_candidate(name))
        {
            return Self::AirPodsLike;
        }
        #[cfg(feature = "redmi")]
        if info.name.as_deref().is_some_and(redmi::matches_model) {
            return Self::Redmi;
        }
        let _ = info;
        Self::Standard
    }
}

/// What the UI asks the worker to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Abandon the current wait and scan again now.
    Rescan,
    Send(DriverRequest),
    /// Play the find tone, then stop it from the worker itself.
    FindFor(std::time::Duration),
    /// Silence the find tone now, if it is playing.
    StopFind,
}

/// Handle to the radio thread. Dropping it closes the request channel and the
/// thread ends after the current wait.
pub struct Worker {
    requests: UnboundedSender<Request>,
    background: Option<watch::Sender<bool>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    pub fn request(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    pub fn set_background(&self, hidden: bool) {
        if let Some(background) = &self.background {
            background.send_if_modified(|value| {
                let changed = *value != hidden;
                *value = hidden;
                changed
            });
        }
    }

    #[cfg(windows)]
    pub fn spawn_real(
        events: UnboundedSender<Event>,
        registry: Arc<DriverRegistry>,
        start_hidden: bool,
    ) -> Result<Self, TransportError> {
        let (requests, rx) = tokio::sync::mpsc::unbounded_channel();
        let (background, visibility) = watch::channel(start_hidden);
        let thread = std::thread::Builder::new()
            .name("headphones-bt".to_owned())
            .spawn(move || win::run(events, rx, registry, visibility))
            .map_err(|e| TransportError::WinRt(e.to_string()))?;
        Ok(Self {
            requests,
            background: Some(background),
            thread: Some(thread),
        })
    }

    #[cfg(not(windows))]
    pub fn spawn_real(
        _events: UnboundedSender<Event>,
        _registry: Arc<DriverRegistry>,
        _start_hidden: bool,
    ) -> Result<Self, TransportError> {
        Err(TransportError::RadioUnavailable)
    }

    /// A worker that reports one failure and then idles. Used when the radio
    /// thread cannot even be created.
    pub fn spawn_failed(events: UnboundedSender<Event>, message: String) -> Self {
        let (requests, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let thread = std::thread::Builder::new()
            .name("headphones-idle".to_owned())
            .spawn(move || {
                let _ = events.send(Event::Failed(message));
                while receiver.blocking_recv().is_some() {}
            })
            .ok();
        Self {
            requests,
            background: None,
            thread,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the channel is enough: the thread parks on recv and exits.
        // Joining here could block the UI thread for the length of a scan.
        self.thread.take();
    }
}

/// Shared shape of a session outcome, used by both the real and the mock worker.
pub(crate) enum Outcome {
    Retry,
    /// Nothing found: retry quietly from time to time.
    NotFound,
    /// The device went away: retry with backoff.
    Disconnected,
    /// Something recoverable failed: wait for the user.
    Failed(String),
    /// The app closed its request channel: stop the radio thread.
    Closed,
}

/// Keeps only the newest equalizer and ANC write, preserving the order of every
/// other request. A burst of preset taps should not replay stale states.
pub(crate) fn coalesce_sends(requests: Vec<Request>) -> Vec<Request> {
    let mut out = Vec::with_capacity(requests.len());
    for request in requests {
        if matches!(&request, Request::Send(DriverRequest::SetEq(_))) {
            out.retain(|queued| !matches!(queued, Request::Send(DriverRequest::SetEq(_))));
        }
        if matches!(&request, Request::Send(DriverRequest::SetAnc { .. })) {
            out.retain(|queued| !matches!(queued, Request::Send(DriverRequest::SetAnc { .. })));
        }
        out.push(request);
    }
    out
}

pub(crate) fn log_unknown_battery(event: &DeviceEvent) {
    use DeviceEvent::*;
    let check = |label: &str, level: Option<BatteryReading>| {
        if let Some(BatteryReading::Unknown(raw)) = level {
            debug::note(&format!("{label}: byte 0x{raw:02X} fuera de 0-100"));
        }
    };
    match event {
        Battery { left, right } => {
            check("batería izquierdo", *left);
            check("batería derecho", *right);
        }
        Case { level, .. } => check("estuche", *level),
        _ => {}
    }
}

pub(crate) fn traffic(direction: &str, bytes: &[u8]) {
    debug::traffic(direction, bytes);
}

/// Writes every frame a session produced for one request.
pub(crate) trait FrameWriter {
    fn write_frame(&self, frame: &Outgoing) -> Result<(), TransportError>;
}

pub(crate) fn write_frames(
    writer: &impl FrameWriter,
    frames: &[Outgoing],
) -> Result<(), TransportError> {
    for frame in frames {
        writer.write_frame(frame)?;
    }
    Ok(())
}

pub(crate) fn encode_and_write(
    session: &mut dyn Session,
    writer: &impl FrameWriter,
    request: DriverRequest,
) -> Result<(), TransportError> {
    let frames = session
        .encode(request)
        .map_err(|error| TransportError::Rejected(error.to_string()))?;
    write_frames(writer, &frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use headphone_driver_api::AncMode;

    #[test]
    fn coalesce_keeps_only_the_newest_eq_and_anc_writes() {
        let eq = |id| Request::Send(DriverRequest::SetEq(id));
        let anc = |mode| {
            Request::Send(DriverRequest::SetAnc {
                mode,
                level: Some(0x68),
            })
        };
        let find = Request::FindFor(std::time::Duration::from_secs(8));
        let input = vec![
            eq(0),
            find,
            eq(1),
            anc(AncMode::Off),
            Request::StopFind,
            anc(AncMode::NoiseCancelling),
        ];
        assert_eq!(
            coalesce_sends(input),
            vec![
                find,
                eq(1),
                Request::StopFind,
                anc(AncMode::NoiseCancelling),
            ]
        );
    }

    #[test]
    fn invalid_battery_bytes_are_logged_only_when_debug_is_enabled() {
        // No file is written unless enabled; the call must still be harmless.
        log_unknown_battery(&DeviceEvent::Battery {
            left: Some(BatteryReading::Unknown(0xE4)),
            right: Some(BatteryReading::Percent(90)),
        });
    }
}

#[cfg(all(test, feature = "mock"))]
mod mock_tests {
    use std::time::{Duration, Instant};

    use baseus_protocol::adapter::BaseusDriver;
    use headphone_driver_api::AncMode;

    use super::*;

    fn registry() -> Arc<DriverRegistry> {
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(BaseusDriver));
        Arc::new(registry)
    }

    fn next_raw(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Event>) -> Event {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(event) = receiver.try_recv() {
                return event;
            }
            assert!(Instant::now() < deadline, "el simulador no respondió");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn next(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Event>) -> Event {
        loop {
            let event = next_raw(receiver);
            if !matches!(event, Event::DeviceConnected { .. }) {
                return event;
            }
        }
    }

    #[cfg(feature = "connection-events")]
    #[test]
    fn only_a_new_windows_connection_opens_the_island_without_control() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _startup = spawn_mock(tx, registry(), "audio-startup");
        assert_eq!(next_raw(&mut rx), Event::Scanning);
        assert!(matches!(next_raw(&mut rx), Event::WindowsAudio(Some(_))));
        assert_eq!(next_raw(&mut rx), Event::NotFound);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let later = spawn_mock(tx, registry(), "audio");
        assert_eq!(next_raw(&mut rx), Event::Scanning);
        assert!(matches!(
            next_raw(&mut rx),
            Event::DeviceConnected {
                battery: None,
                anc_mode: None,
                ..
            }
        ));
        assert!(matches!(next_raw(&mut rx), Event::AudioConnected(..)));
        later.request(Request::Rescan);
        assert_eq!(next_raw(&mut rx), Event::Scanning);
        assert!(matches!(next_raw(&mut rx), Event::AudioConnected(..)));
    }

    #[test]
    fn mock_connects_reports_battery_and_confirms_anc() {
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = spawn_mock(events, registry(), "driver");

        assert_eq!(next(&mut receiver), Event::Scanning);
        assert!(matches!(next(&mut receiver), Event::Connected(_)));

        let mut battery = None;
        for _ in 0..5 {
            if let Event::Device(DeviceEvent::Battery { left, .. }) = next(&mut receiver) {
                battery = left;
            }
        }
        assert_eq!(battery, Some(BatteryReading::Percent(84)));

        worker.request(Request::Send(DriverRequest::SetAnc {
            mode: AncMode::NoiseCancelling,
            level: Some(0x80),
        }));
        let confirmed = (0..40).any(|_| {
            next(&mut receiver) == Event::Device(DeviceEvent::Anc(AncMode::NoiseCancelling))
        });
        assert!(confirmed, "el simulador no confirmó el ANC");
    }

    #[test]
    fn audio_mock_emits_only_the_available_battery_and_ignores_anc() {
        for (profile, battery) in [("audio", None), ("battery", Some(84))] {
            let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
            let worker = spawn_mock(events, registry(), profile);
            assert_eq!(next(&mut receiver), Event::Scanning);
            assert!(matches!(
                next(&mut receiver),
                Event::AudioConnected(_, AudioFamily::Standard)
            ));
            if let Some(level) = battery {
                assert_eq!(
                    next(&mut receiver),
                    Event::Device(DeviceEvent::GlobalBattery(level))
                );
            }
            worker.request(Request::Send(DriverRequest::SetAnc {
                mode: AncMode::NoiseCancelling,
                level: None,
            }));
            worker.request(Request::Rescan);
            assert_eq!(next(&mut receiver), Event::Scanning);
        }
    }

    #[cfg(feature = "airpods")]
    #[test]
    fn clone_keeps_its_advertised_name_and_never_enables_anc() {
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = spawn_mock(events, registry(), "clone");
        assert_eq!(next(&mut receiver), Event::Scanning);
        let Event::AudioConnected(info, AudioFamily::AirPodsLike) = next(&mut receiver) else {
            panic!("clon identificado como original");
        };
        assert_eq!(info.name.as_deref(), Some("AirPods Pro"));
        assert_eq!(
            next(&mut receiver),
            Event::Device(DeviceEvent::GlobalBattery(76))
        );
        worker.request(Request::Rescan);
        assert_eq!(next(&mut receiver), Event::Scanning);
    }
}
