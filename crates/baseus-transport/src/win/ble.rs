//! WinRT worker for the registered Bluetooth drivers.
//!
//! The thread that calls [`run`] owns every WinRT call. Async operations are
//! waited on with `join()`, which blocks that thread only, never the UI.
//!
//! Discovery is deliberately unfiltered: drivers declare their GATT service
//! UUIDs and name prefixes, and matching after the advertisement arrives is
//! what the upstream captures show working.

use std::sync::Arc;
use std::time::Duration;

use headphone_driver_api::{
    BleGatt, Channel, DeviceInfo, DriverRegistry, Outgoing, Request as DriverRequest, Session,
    Transport, Uuid,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::sync::Notify;
use tokio::time::Instant;
use windows::core::{IInspectable, GUID};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEScanningMode,
};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattCharacteristicProperties,
    GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus,
    GattDeviceService, GattValueChangedEventArgs, GattWriteOption,
};
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

use super::rfcomm;
use crate::{Event, FrameWriter, Outcome, Request, TransportError};

const SCAN_TIMEOUT: Duration = Duration::from_secs(15);
/// Shorter scan used by the quiet retries after "not found".
const RETRY_SCAN: Duration = Duration::from_secs(3);
/// How often the worker tries again on its own while the buds are missing.
const NOT_FOUND_RETRY: Duration = Duration::from_secs(4);
const BACKGROUND_RETRY: Duration = Duration::from_secs(30);
/// Stand-in deadline when no find tone is playing.
const IDLE_SLEEP: Duration = Duration::from_secs(24 * 60 * 60);
const CONNECT_BACKOFF_START: Duration = Duration::from_secs(2);
const CONNECT_BACKOFF_MAX: Duration = Duration::from_secs(30);

impl From<windows::core::Error> for TransportError {
    fn from(value: windows::core::Error) -> Self {
        Self::WinRt(value.message())
    }
}

fn guid(uuid: Uuid) -> GUID {
    GUID::from_u128(uuid.as_u128())
}

/// Keeps the worker thread inside an MTA for as long as it makes WinRT calls.
///
/// Without this the first activation (`BluetoothLEAdvertisementWatcher::new`)
/// fails with `CO_E_NOTINITIALIZED`: the apartment of the UI thread does not
/// apply to the thread that owns the radio.
struct Apartment;

impl Apartment {
    fn init() -> Option<Self> {
        // SAFETY: `RoUninitialize` runs in the same thread when this drops.
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Some(Self),
            Err(_) => None,
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful `RoInitialize` above.
        unsafe { RoUninitialize() };
    }
}

pub fn run(
    events: UnboundedSender<Event>,
    mut requests: UnboundedReceiver<Request>,
    registry: Arc<DriverRegistry>,
    mut background: watch::Receiver<bool>,
) {
    let _apartment = Apartment::init();
    let retry = Arc::new(Notify::new());
    let _observer =
        super::connections::Observer::start(events.clone(), retry.clone()).map_err(|error| {
            crate::debug::note(&format!("observador de conexiones: {error}"));
        });

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = events.send(Event::Failed(format!(
                "No se pudo iniciar el servicio de conexión: {error}"
            )));
            return;
        }
    };

    runtime.block_on(async move {
        let mut battery_address = None;
        let mut backoff = CONNECT_BACKOFF_START;
        // Only explicit attempts announce "buscando"; a quiet retry leaves the
        // status screen untouched so it does not flicker.
        let mut announce = true;
        let mut notified = false;
        let mut scan_timeout = SCAN_TIMEOUT;

        loop {
            let attempt_started = Instant::now();
            if announce {
                let _ = events.send(Event::Scanning);
            }

            let timeout = if *background.borrow() {
                RETRY_SCAN
            } else {
                scan_timeout
            };
            let (connected, outcome) =
                session(&events, &mut requests, timeout, &registry, &retry, &mut battery_address).await;
            if connected {
                // A working link resets the wait, even if it drops right away.
                backoff = CONNECT_BACKOFF_START;
            }

            match outcome {
                Outcome::Retry => {
                    announce = false;
                    scan_timeout = RETRY_SCAN;
                }
                Outcome::NotFound => {
                    if !notified {
                        let _ = events.send(Event::NotFound);
                        notified = true;
                    }
                    let wait = tokio::select! {
                        outcome = wait_for_attempt(&mut requests, &mut background, attempt_started) => outcome,
                        _ = retry.notified() => Err(()),
                    };
                    match wait {
                        Ok(true) => {
                            announce = true;
                            notified = false;
                            scan_timeout = SCAN_TIMEOUT;
                        }
                        Ok(false) => return,
                        Err(_) => {
                            announce = false;
                            scan_timeout = RETRY_SCAN;
                        }
                    }
                }
                Outcome::Disconnected => {
                    let _ = events.send(Event::Disconnected);
                    notified = false;
                    announce = true;
                    scan_timeout = SCAN_TIMEOUT;
                    let wait = tokio::select! {
                        result = tokio::time::timeout(backoff, wait_for_rescan(&mut requests)) => result,
                        _ = retry.notified() => Ok(true),
                    };
                    match wait {
                        Ok(false) => return,
                        Ok(true) => backoff = CONNECT_BACKOFF_START,
                        Err(_) => backoff = (backoff * 2).min(CONNECT_BACKOFF_MAX),
                    }
                }
                Outcome::Failed(message) => {
                    let _ = events.send(Event::Failed(message));
                    notified = false;
                    let resume = tokio::select! {
                        result = wait_for_rescan(&mut requests) => result,
                        _ = retry.notified() => true,
                        _ = tokio::time::sleep(BACKGROUND_RETRY) => true,
                    };
                    if !resume {
                        return;
                    }
                    backoff = CONNECT_BACKOFF_START;
                    announce = true;
                    scan_timeout = SCAN_TIMEOUT;
                }
                Outcome::Closed => return,
            }
        }
    });
}

async fn wait_for_attempt(
    requests: &mut UnboundedReceiver<Request>,
    background: &mut watch::Receiver<bool>,
    attempt_started: Instant,
) -> Result<bool, ()> {
    let foreground_deadline = Instant::now() + NOT_FOUND_RETRY.saturating_sub(RETRY_SCAN);
    loop {
        let deadline = if *background.borrow_and_update() {
            attempt_started + BACKGROUND_RETRY
        } else {
            foreground_deadline
        };
        tokio::select! {
            result = wait_for_rescan(requests) => return Ok(result),
            _ = tokio::time::sleep_until(deadline) => return Err(()),
            changed = background.changed() => {
                if changed.is_err() {
                    return Ok(false);
                }
            }
        }
    }
}

/// Returns true when the user asked for a new scan, false when the app is closing.
pub(super) async fn wait_for_rescan(requests: &mut UnboundedReceiver<Request>) -> bool {
    loop {
        match requests.recv().await {
            Some(Request::Rescan) => return true,
            Some(_) => continue,
            None => return false,
        }
    }
}

async fn session(
    events: &UnboundedSender<Event>,
    requests: &mut UnboundedReceiver<Request>,
    scan_timeout: Duration,
    registry: &Arc<DriverRegistry>,
    retry: &Notify,
    battery_address: &mut Option<u64>,
) -> (bool, Outcome) {
    let (notify_tx, mut notify_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let (gone_tx, mut gone_rx) = tokio::sync::mpsc::unbounded_channel::<()>();

    let opened = open_connection(registry, scan_timeout, notify_tx, gone_tx, retry).await;
    let (connection, info) = match opened {
        Ok(None) => return (false, Outcome::Retry),
        Ok(Some(found)) => found,
        Err(error) => {
            crate::debug::note(&format!("canal de control: {error}"));
            if let Some(outcome) =
                super::audio::observe(events, requests, retry, battery_address).await
            {
                return (true, outcome);
            }
            return (
                false,
                match error {
                    TransportError::NotFound => Outcome::NotFound,
                    error => Outcome::Failed(friendly(&error)),
                },
            );
        }
    };
    let Some(driver) = registry.resolve(&info) else {
        return (false, Outcome::NotFound);
    };
    let mut device_session = driver.create_session(&info);
    let mut first_events = Vec::new();
    if driver.requires_response() {
        let initial = crate::write_frames(&connection, &device_session.initial_frames());
        let reply = async {
            loop {
                let bytes = tokio::select! {
                    bytes = notify_rx.recv() => bytes?,
                    _ = gone_rx.recv() => return None,
                };
                crate::traffic("RX", &bytes);
                let decoded = device_session.feed(&bytes);
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
        };
        let decoded = if initial.is_ok() {
            tokio::time::timeout(Duration::from_secs(3), reply)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        if let Some(decoded) = decoded {
            first_events = decoded;
        } else {
            drop(connection);
            return match super::audio::observe(events, requests, retry, battery_address).await {
                Some(outcome) => (true, outcome),
                None => (false, Outcome::NotFound),
            };
        }
    }

    if !driver.requires_response() {
        let initial = crate::write_frames(&connection, &device_session.initial_frames());
        if let Err(error) = initial {
            return (true, Outcome::Failed(friendly(&error)));
        }
    }
    crate::debug::note("canal de control: disponible");
    let _ = events.send(Event::Connected(info));
    for event in first_events {
        crate::log_unknown_battery(&event);
        let _ = events.send(Event::Device(event));
    }

    let mut find_deadline: Option<tokio::time::Instant> = None;
    loop {
        let deadline = find_deadline.unwrap_or_else(|| tokio::time::Instant::now() + IDLE_SLEEP);
        tokio::select! {
            Some(bytes) = notify_rx.recv() => {
                crate::traffic("RX", &bytes);
                for event in device_session.feed(&bytes) {
                    crate::log_unknown_battery(&event);
                    let _ = events.send(Event::Device(event));
                }
            }
            request = requests.recv() => match request {
                Some(Request::Rescan) => {
                    // Leaving the session drops the link, so silence the tone first.
                    let _ = set_find(&mut *device_session, &connection, false);
                    return (true, Outcome::Disconnected);
                }
                Some(Request::Send(command)) => {
                    let coalesce = matches!(
                        &command,
                        DriverRequest::SetEq(_) | DriverRequest::SetAnc { .. }
                    );
                    let mut batch = vec![Request::Send(command)];
                    if coalesce {
                        while let Ok(next) = requests.try_recv() {
                            batch.push(next);
                        }
                    }
                    for request in crate::coalesce_sends(batch) {
                        match request {
                            Request::Rescan => {
                                let _ = set_find(&mut *device_session, &connection, false);
                                return (true, Outcome::Disconnected);
                            }
                            Request::Send(command) => {
                                if let Err(error) =
                                    crate::encode_and_write(&mut *device_session, &connection, command)
                                {
                                    return (true, Outcome::Failed(friendly(&error)));
                                }
                            }
                            Request::FindFor(duration) => {
                                if let Err(error) = set_find(&mut *device_session, &connection, true) {
                                    return (true, Outcome::Failed(friendly(&error)));
                                }
                                find_deadline =
                                    Some(tokio::time::Instant::now() + duration);
                            }
                            Request::StopFind => {
                                let _ = set_find(&mut *device_session, &connection, false);
                                find_deadline = None;
                            }
                        }
                    }
                }
                Some(Request::FindFor(duration)) => {
                    if let Err(error) = set_find(&mut *device_session, &connection, true) {
                        return (true, Outcome::Failed(friendly(&error)));
                    }
                    find_deadline = Some(tokio::time::Instant::now() + duration);
                }
                Some(Request::StopFind) => {
                    let _ = set_find(&mut *device_session, &connection, false);
                    find_deadline = None;
                }
                None => {
                    let _ = set_find(&mut *device_session, &connection, false);
                    return (true, Outcome::Closed);
                }
            },
            _ = tokio::time::sleep_until(deadline) => {
                if find_deadline.take().is_some() {
                    let _ = set_find(&mut *device_session, &connection, false);
                }
            }
            _ = gone_rx.recv() => {
                let _ = set_find(&mut *device_session, &connection, false);
                return (true, Outcome::Disconnected);
            }
            else => {
                let _ = set_find(&mut *device_session, &connection, false);
                return (true, Outcome::Disconnected);
            }
        }
    }
}

fn set_find(
    session: &mut dyn Session,
    connection: &impl FrameWriter,
    on: bool,
) -> Result<(), TransportError> {
    crate::encode_and_write(session, connection, DriverRequest::Find { on })
}

enum Link {
    Ble(Connection),
    Rfcomm(rfcomm::Connection),
}

impl FrameWriter for Link {
    fn write_frame(&self, frame: &Outgoing) -> Result<(), TransportError> {
        match self {
            Self::Ble(link) => link.write_frame(frame),
            Self::Rfcomm(link) => link.write_frame(frame),
        }
    }
}

async fn open_connection(
    registry: &Arc<DriverRegistry>,
    scan_timeout: Duration,
    notifications: UnboundedSender<Vec<u8>>,
    gone: UnboundedSender<()>,
    retry: &Notify,
) -> Result<Option<(Link, DeviceInfo)>, TransportError> {
    let found = if let Some(device) = find_connected_device(registry)? {
        device
    } else {
        let serial = rfcomm::find(registry, &notifications, &gone);
        match serial {
            Ok(Some((link, info))) => return Ok(Some((Link::Rfcomm(link), info))),
            other => {
                if !registry
                    .drivers()
                    .any(|d| matches!(d.transport(), Transport::Ble(_)))
                {
                    other?;
                    return Err(TransportError::NotFound);
                }
                let scanned = tokio::select! {
                    result = scan_ble(registry, scan_timeout) => result?,
                    _ = retry.notified() => return Ok(None),
                };
                match scanned {
                    Some(device) => device,
                    None => {
                        other?;
                        return Err(TransportError::NotFound);
                    }
                }
            }
        }
    };
    let (address, info) = found;
    let Some(Transport::Ble(config)) = registry.resolve(&info).map(|d| d.transport()) else {
        return Err(TransportError::NotFound);
    };
    let link = Connection::open(address, &config, notifications, gone)?;
    Ok(Some((Link::Ble(link), info)))
}

/// Buds already connected to Windows stop advertising, so ask the device
/// enumerator first and skip the scan when a known GATT service is present.
fn find_connected_device(
    registry: &DriverRegistry,
) -> Result<Option<(u64, DeviceInfo)>, TransportError> {
    let found = (|| -> windows::core::Result<Option<(u64, DeviceInfo)>> {
        for driver in registry.drivers() {
            let Transport::Ble(config) = driver.transport() else {
                continue;
            };
            for endpoint in &config.services {
                let selector =
                    GattDeviceService::GetDeviceSelectorFromUuid(guid(endpoint.service))?;
                let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
                for entry in devices {
                    let id = entry.Id()?;
                    let device = match GattDeviceService::FromIdAsync(&id)?
                        .join()
                        .and_then(|service| service.Device())
                    {
                        Ok(device) => device,
                        Err(error) => {
                            crate::debug::note(&format!("enumeración de servicios GATT: {error}"));
                            continue;
                        }
                    };
                    let address = device.BluetoothAddress()?;
                    let name = device
                        .Name()
                        .ok()
                        .map(|name| name.to_string())
                        .filter(|name| !name.is_empty());
                    let info = DeviceInfo {
                        name,
                        service_uuids: vec![endpoint.service],
                        paired: true,
                        address: Some(address),
                    };
                    if registry
                        .resolve(&info)
                        .is_some_and(|d| matches!(d.transport(), Transport::Ble(_)))
                    {
                        return Ok(Some((address, info)));
                    }
                }
            }
        }
        Ok(None)
    })();
    Ok(found.unwrap_or_else(|error| {
        crate::debug::note(&format!("enumeración GATT: {error}"));
        None
    }))
}

async fn scan_ble(
    registry: &Arc<DriverRegistry>,
    scan_timeout: Duration,
) -> Result<Option<(u64, DeviceInfo)>, TransportError> {
    // Creating or starting the watcher fails when the radio is off or policy
    // blocks it. Windows returns several different HRESULTs for that, so the
    // type, not the message, is what the UI sees.
    let watcher =
        BluetoothLEAdvertisementWatcher::new().map_err(|_| TransportError::RadioUnavailable)?;
    watcher
        .SetScanningMode(BluetoothLEScanningMode::Active)
        .map_err(|_| TransportError::RadioUnavailable)?;

    let (found_tx, mut found_rx) = tokio::sync::mpsc::channel::<(u64, DeviceInfo)>(1);
    let callback_registry = Arc::clone(registry);
    let handler = TypedEventHandler::<
        BluetoothLEAdvertisementWatcher,
        BluetoothLEAdvertisementReceivedEventArgs,
    >::new(move |_sender, args| {
        let Ok(args) = args.ok() else {
            return Ok(());
        };
        let Ok(address) = args.BluetoothAddress() else {
            return Ok(());
        };
        let Ok(advertisement) = args.Advertisement() else {
            return Ok(());
        };
        let name = advertisement
            .LocalName()
            .ok()
            .map(|name| name.to_string())
            .filter(|name| !name.is_empty());
        let mut service_uuids = Vec::new();
        if let Ok(uuids) = advertisement.ServiceUuids() {
            if let Ok(size) = uuids.Size() {
                for index in 0..size {
                    if let Ok(uuid) = uuids.GetAt(index) {
                        service_uuids.push(Uuid::from_u128(uuid.to_u128()));
                    }
                }
            }
        }
        let info = DeviceInfo {
            name,
            service_uuids,
            paired: false,
            address: Some(address),
        };
        if callback_registry.resolve(&info).is_some() {
            let _ = found_tx.try_send((address, info));
        }
        Ok(())
    });

    let token = watcher.Received(&handler)?;
    struct Scan(BluetoothLEAdvertisementWatcher, i64);
    impl Drop for Scan {
        fn drop(&mut self) {
            let _ = self.0.Stop();
            let _ = self.0.RemoveReceived(self.1);
        }
    }
    let scan = Scan(watcher, token);
    scan.0
        .Start()
        .map_err(|_| TransportError::RadioUnavailable)?;
    Ok(tokio::time::timeout(scan_timeout, found_rx.recv())
        .await
        .ok()
        .flatten())
}

/// A live session: one GATT service endpoint plus its characteristics.
struct Endpoint {
    _service: GattDeviceService,
    write: GattCharacteristic,
    notify: GattCharacteristic,
    notify_token: i64,
}

/// A live GATT connection. Dropping it unsubscribes and closes the device.
struct Connection {
    device: BluetoothLEDevice,
    endpoints: Vec<Endpoint>,
    status_token: i64,
}

impl Connection {
    fn open(
        address: u64,
        config: &BleGatt,
        notifications: UnboundedSender<Vec<u8>>,
        gone: UnboundedSender<()>,
    ) -> Result<Self, TransportError> {
        let device = BluetoothLEDevice::FromBluetoothAddressAsync(address)?.join()?;
        let mut endpoints = Vec::with_capacity(config.services.len());
        for spec in &config.services {
            let service = open_service(&device, spec.service)?;
            let notify = characteristic(&service, spec.notify, true)?;
            let write = characteristic(&service, spec.write, false)?;

            let sender = notifications.clone();
            let value_handler =
                TypedEventHandler::<GattCharacteristic, GattValueChangedEventArgs>::new(
                    move |_sender, args| {
                        let Ok(args) = args.ok() else {
                            return Ok(());
                        };
                        if let Ok(buffer) = args.CharacteristicValue() {
                            if let Ok(reader) = DataReader::FromBuffer(&buffer) {
                                let length = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
                                let mut bytes = vec![0u8; length];
                                if reader.ReadBytes(&mut bytes).is_ok() {
                                    let _ = sender.send(bytes);
                                }
                            }
                        }
                        Ok(())
                    },
                );
            let notify_token = notify.ValueChanged(&value_handler)?;

            let properties = notify.CharacteristicProperties()?;
            let descriptor = if properties.contains(GattCharacteristicProperties::Notify) {
                GattClientCharacteristicConfigurationDescriptorValue::Notify
            } else {
                GattClientCharacteristicConfigurationDescriptorValue::Indicate
            };
            let subscribed = notify
                .WriteClientCharacteristicConfigurationDescriptorAsync(descriptor)?
                .join()?;
            if subscribed != GattCommunicationStatus::Success {
                return Err(TransportError::ServiceNotFound);
            }
            endpoints.push(Endpoint {
                _service: service,
                write,
                notify,
                notify_token,
            });
        }
        if endpoints.is_empty() {
            return Err(TransportError::ServiceNotFound);
        }

        let status_handler =
            TypedEventHandler::<BluetoothLEDevice, IInspectable>::new(move |sender, _| {
                let Ok(sender) = sender.ok() else {
                    return Ok(());
                };
                let disconnected = sender
                    .ConnectionStatus()
                    .map(|status| status == BluetoothConnectionStatus::Disconnected)
                    .unwrap_or(false);
                if disconnected {
                    let _ = gone.send(());
                }
                Ok(())
            });
        let status_token = device.ConnectionStatusChanged(&status_handler)?;

        Ok(Self {
            device,
            endpoints,
            status_token,
        })
    }

    fn write(&self, frame: &Outgoing) -> Result<(), TransportError> {
        let endpoint = match frame.channel {
            Channel::Primary => self.endpoints.first(),
            Channel::Secondary => self.endpoints.get(1),
        };
        let endpoint = endpoint.ok_or(TransportError::ServiceNotFound)?;
        crate::debug::traffic("TX", &frame.bytes);
        let writer = DataWriter::new()?;
        writer.WriteBytes(&frame.bytes)?;
        let buffer = writer.DetachBuffer()?;
        let properties = endpoint.write.CharacteristicProperties()?;
        let option = if properties.contains(GattCharacteristicProperties::Write) {
            GattWriteOption::WriteWithResponse
        } else {
            GattWriteOption::WriteWithoutResponse
        };
        let status = endpoint
            .write
            .WriteValueWithOptionAsync(&buffer, option)?
            .join()?;
        match status {
            GattCommunicationStatus::Success => Ok(()),
            other => Err(TransportError::Rejected(format!("{other:?}"))),
        }
    }
}

impl crate::FrameWriter for Connection {
    fn write_frame(&self, frame: &Outgoing) -> Result<(), TransportError> {
        self.write(frame)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        for endpoint in &self.endpoints {
            let _ = endpoint.notify.RemoveValueChanged(endpoint.notify_token);
            let _ = endpoint
                .notify
                .WriteClientCharacteristicConfigurationDescriptorAsync(
                    GattClientCharacteristicConfigurationDescriptorValue::None,
                );
        }
        let _ = self.device.RemoveConnectionStatusChanged(self.status_token);
        let _ = self.device.Close();
    }
}

fn open_service(
    device: &BluetoothLEDevice,
    uuid: Uuid,
) -> Result<GattDeviceService, TransportError> {
    let services = device.GetGattServicesForUuidAsync(guid(uuid))?.join()?;
    if services.Status()? != GattCommunicationStatus::Success {
        return Err(TransportError::ServiceNotFound);
    }
    let services = services.Services()?;
    if services.Size()? == 0 {
        return Err(TransportError::ServiceNotFound);
    }
    Ok(services.GetAt(0)?)
}

/// Finds a characteristic by UUID or, when the driver leaves the UUID open, by
/// the first one advertising the needed property in that service.
fn characteristic(
    service: &GattDeviceService,
    uuid: Option<Uuid>,
    notify: bool,
) -> Result<GattCharacteristic, TransportError> {
    if let Some(uuid) = uuid {
        let result = service.GetCharacteristicsForUuidAsync(guid(uuid))?.join()?;
        if result.Status()? != GattCommunicationStatus::Success {
            return Err(TransportError::ServiceNotFound);
        }
        let characteristics = result.Characteristics()?;
        if characteristics.Size()? == 0 {
            return Err(TransportError::ServiceNotFound);
        }
        return Ok(characteristics.GetAt(0)?);
    }

    let result = service.GetCharacteristicsAsync()?.join()?;
    if result.Status()? != GattCommunicationStatus::Success {
        return Err(TransportError::ServiceNotFound);
    }
    let characteristics = result.Characteristics()?;
    for index in 0..characteristics.Size()? {
        let candidate = characteristics.GetAt(index)?;
        let properties = candidate.CharacteristicProperties()?;
        let matches = if notify {
            properties.contains(GattCharacteristicProperties::Notify)
                || properties.contains(GattCharacteristicProperties::Indicate)
        } else {
            properties.contains(GattCharacteristicProperties::Write)
                || properties.contains(GattCharacteristicProperties::WriteWithoutResponse)
        };
        if matches {
            return Ok(candidate);
        }
    }
    Err(TransportError::ServiceNotFound)
}

/// Turn the Windows error codes into something a person can act on.
fn friendly(error: &TransportError) -> String {
    match error {
        TransportError::NoAdapter => {
            "Windows no encuentra el adaptador Bluetooth. Revisa que esté encendido.".to_owned()
        }
        TransportError::RadioUnavailable => {
            "El Bluetooth está apagado o Windows no permite usarlo. Enciéndelo en \
             Configuración y vuelve a intentarlo."
                .to_owned()
        }
        TransportError::ServiceNotFound => {
            "Los audífonos se conectaron, pero no exponen el servicio esperado. Puede que \
             este modelo no sea compatible."
                .to_owned()
        }
        TransportError::Rejected(_) => {
            "Los audífonos rechazaron el cambio. Prueba otra vez.".to_owned()
        }
        TransportError::NotFound => "No se encontraron los audífonos.".to_owned(),
        TransportError::Disconnected => "Se perdió la conexión.".to_owned(),
        TransportError::WinRt(raw) => {
            let lower = raw.to_lowercase();
            if lower.contains("radio") || lower.contains("0x800710df") {
                "El Bluetooth está apagado o Windows no permite usarlo. Enciéndelo en \
                 Configuración y vuelve a intentarlo."
                    .to_owned()
            } else if lower.contains("0x80070490") {
                "Windows no encuentra el adaptador Bluetooth. Revisa que esté encendido.".to_owned()
            } else if lower.contains("0x80070005") {
                "Windows bloqueó el acceso al Bluetooth. Revisa los permisos en Configuración."
                    .to_owned()
            } else {
                "No se pudo completar la conexión. Vuelve a intentarlo en unos segundos.".to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn background_retries_after_thirty_seconds_and_showing_the_window_wakes_it() {
        let (_send, mut requests) = tokio::sync::mpsc::unbounded_channel();
        let (visibility, mut background) = watch::channel(true);
        let start = Instant::now();
        assert_eq!(
            wait_for_attempt(&mut requests, &mut background, start).await,
            Err(())
        );
        assert_eq!(start.elapsed(), BACKGROUND_RETRY);

        let start = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            visibility.send(false).unwrap();
            std::future::pending::<()>().await;
        });
        assert_eq!(
            wait_for_attempt(&mut requests, &mut background, start).await,
            Err(())
        );
        assert_eq!(start.elapsed(), Duration::from_secs(2));
    }

    #[test]
    fn a_radio_that_is_not_ready_asks_the_user_to_turn_bluetooth_on() {
        let message = friendly(&TransportError::WinRt(
            "El dispositivo no está listo para su uso. (0x800710DF)".to_owned(),
        ));
        assert!(message.contains("Bluetooth está apagado"), "{message}");
    }

    #[test]
    fn a_missing_device_says_so_instead_of_blaming_the_radio() {
        let message = friendly(&TransportError::NotFound);
        assert!(message.contains("No se encontraron"), "{message}");
    }

    #[test]
    fn unknown_failures_stay_generic() {
        let message = friendly(&TransportError::WinRt("0x80004005".to_owned()));
        assert!(message.contains("No se pudo completar"), "{message}");
    }
}
