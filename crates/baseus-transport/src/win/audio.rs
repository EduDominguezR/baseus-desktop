use std::time::Duration;

use headphone_driver_api::{DeviceEvent, DeviceInfo, Uuid};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;
use windows::core::{IInspectable, GUID};
use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
use windows::Devices::Bluetooth::{
    BluetoothCacheMode, BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice,
    BluetoothMajorClass,
};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataReader;

use crate::{AudioFamily, Event, Outcome, Request};

struct AudioLink {
    device: BluetoothDevice,
    token: i64,
}

impl Drop for AudioLink {
    fn drop(&mut self) {
        let _ = self.device.RemoveConnectionStatusChanged(self.token);
    }
}

fn find() -> windows::core::Result<Option<(BluetoothDevice, DeviceInfo)>> {
    // Windows owns the audio link. Looking it up must not pair or activate another profile.
    let selector = BluetoothDevice::GetDeviceSelectorFromConnectionStatus(
        BluetoothConnectionStatus::Connected,
    )?;
    let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
    for entry in devices {
        if !entry.Pairing()?.IsPaired()? {
            continue;
        }
        let device = match BluetoothDevice::FromIdAsync(&entry.Id()?)?.join() {
            Ok(device) => device,
            Err(error) => {
                crate::debug::note(&format!(
                    "audio Windows: dispositivo no disponible: {error}"
                ));
                continue;
            }
        };
        let class = device.ClassOfDevice()?;
        if class.MajorClass()? != BluetoothMajorClass::AudioVideo
            || device.ConnectionStatus()? != BluetoothConnectionStatus::Connected
        {
            continue;
        }
        let info = DeviceInfo {
            name: Some(entry.Name()?.to_string()),
            address: Some(device.BluetoothAddress()?),
            paired: true,
            service_uuids: Vec::new(),
        };
        return Ok(Some((device, info)));
    }
    Ok(None)
}

pub(super) async fn observe(
    events: &UnboundedSender<Event>,
    requests: &mut UnboundedReceiver<Request>,
    retry: &Notify,
    battery_address: &mut Option<u64>,
) -> Option<Outcome> {
    let (device, info) = match find() {
        Ok(found) => found?,
        Err(error) => {
            crate::debug::note(&format!("audio Windows: enumeración fallida: {error}"));
            return None;
        }
    };
    let address = info.address?;
    let (gone_tx, mut gone_rx) = mpsc::unbounded_channel();
    let handler = TypedEventHandler::<BluetoothDevice, IInspectable>::new(move |sender, _| {
        if sender
            .ok()
            .and_then(|device| device.ConnectionStatus())
            .is_ok_and(|state| state == BluetoothConnectionStatus::Disconnected)
        {
            let _ = gone_tx.send(());
        }
        Ok(())
    });
    let token = device.ConnectionStatusChanged(&handler).ok()?;
    let link = AudioLink { device, token };
    if link.device.ConnectionStatus().ok()? != BluetoothConnectionStatus::Connected {
        return None;
    }

    let family = AudioFamily::classify(&info);
    #[cfg(feature = "airpods")]
    let try_aap = info
        .name
        .as_deref()
        .is_some_and(crate::airpods::name_matches);
    let _ = events.send(Event::AudioConnected(info, family));
    let probe_battery = battery_address.replace(address) != Some(address);
    #[cfg(feature = "airpods")]
    let _proximity = if family == AudioFamily::AirPodsLike {
        super::proximity::ProximityWatcher::start(address, events.clone()).ok()
    } else {
        None
    };
    let battery = async {
        if probe_battery {
            if let Ok(Ok(Some(level))) =
                tokio::time::timeout(Duration::from_secs(3), read_battery(address)).await
            {
                let _ = events.send(Event::Device(DeviceEvent::GlobalBattery(level)));
            }
        }
        std::future::pending::<Outcome>().await
    };
    #[cfg(feature = "airpods")]
    if try_aap {
        let (tx, mut telemetry) = mpsc::unbounded_channel();
        let (commands, rx) = mpsc::unbounded_channel();
        tokio::task::spawn_blocking(move || super::aap_link::run(address, tx, rx));
        tokio::pin!(battery);
        loop {
            tokio::select! {
                result = &mut battery => return Some(result),
                _ = gone_rx.recv() => {
                    *battery_address = None;
                    return Some(Outcome::Disconnected);
                }
                _ = retry.notified() => return Some(Outcome::Retry),
                Some(event) = telemetry.recv() => {
                    let _ = events.send(event);
                }
                request = requests.recv() => match request {
                    Some(Request::Rescan) => return Some(Outcome::Disconnected),
                    Some(request @ Request::Send(_)) => { let _ = commands.send(request); }
                    Some(_) => {}
                    None => return Some(Outcome::Closed),
                }
            }
        }
    }
    Some(tokio::select! {
        result = battery => result,
        _ = gone_rx.recv() => {
            *battery_address = None;
            Outcome::Disconnected
        }
        _ = retry.notified() => Outcome::Retry,
        _ = tokio::time::sleep(Duration::from_secs(30)) => Outcome::Retry,
        rescan = super::ble::wait_for_rescan(requests) => {
            if rescan { Outcome::Disconnected } else { Outcome::Closed }
        }
    })
}

async fn read_battery(address: u64) -> windows::core::Result<Option<u8>> {
    let device = BluetoothLEDevice::FromBluetoothAddressAsync(address)?.await?;
    let services = device
        .GetGattServicesForUuidAsync(short_guid(0x180f))?
        .await?;
    if services.Status()? != GattCommunicationStatus::Success {
        return Ok(None);
    }
    for service in services.Services()? {
        let characteristics = service
            .GetCharacteristicsForUuidAsync(short_guid(0x2a19))?
            .await?;
        if characteristics.Status()? != GattCommunicationStatus::Success {
            continue;
        }
        for characteristic in characteristics.Characteristics()? {
            let value = characteristic
                .ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?
                .await?;
            if value.Status()? == GattCommunicationStatus::Success {
                let reader = DataReader::FromBuffer(&value.Value()?)?;
                if reader.UnconsumedBufferLength()? == 1 {
                    let level = reader.ReadByte()?;
                    return Ok((level <= 100).then_some(level));
                }
            }
        }
    }
    Ok(None)
}

fn short_guid(uuid: u16) -> GUID {
    GUID::from_u128(Uuid::from_u16(uuid).as_u128())
}
