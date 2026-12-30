use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use headphone_driver_api::DeviceInfo;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::Notify;
use windows::core::{IInspectable, HSTRING};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothMajorClass, BluetoothMinorClass};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
};
use windows::Foundation::{IPropertyValue, TypedEventHandler};

#[cfg(feature = "connection-events")]
use crate::AudioFamily;
use crate::{connections::Connections, Event};

const CONNECTED: &str = "System.Devices.Aep.IsConnected";

#[derive(Default)]
struct State {
    tracker: Connections,
    entries: HashMap<String, DeviceInformation>,
    addresses: HashMap<String, u64>,
    connected: Vec<(DeviceInfo, bool)>,
}

impl State {
    fn disconnect(&mut self, address: u64, events: &UnboundedSender<Event>) {
        self.tracker.update(address, true, false, Instant::now());
        let old = self.connected.first().and_then(|(info, _)| info.address);
        self.connected
            .retain(|(info, _)| info.address != Some(address));
        if old == Some(address) {
            let _ = events.send(Event::WindowsAudio(self.connected.first().cloned()));
        }
        #[cfg(feature = "connection-events")]
        let _ = events.send(Event::DeviceDisconnected(address));
    }
}

fn report(
    state: &mut State,
    entry: &DeviceInformation,
    events: &UnboundedSender<Event>,
    retry: &Notify,
) {
    let read = || -> windows::core::Result<_> {
        use windows::core::Interface;
        let connected = entry
            .Properties()?
            .Lookup(&HSTRING::from(CONNECTED))?
            .cast::<IPropertyValue>()?
            .GetBoolean()?;
        let device = BluetoothDevice::FromIdAsync(&entry.Id()?)?.join()?;
        let address = device.BluetoothAddress()?;
        let class = device.ClassOfDevice()?;
        let audio = class.MajorClass()? == BluetoothMajorClass::AudioVideo;
        let headphones =
            audio && class.MinorClass().ok() == Some(BluetoothMinorClass::AudioVideoHeadphones);
        let paired = entry.Pairing()?.IsPaired()?;
        Ok((
            address,
            audio && paired,
            connected,
            entry.Name()?.to_string(),
            headphones,
        ))
    };
    let (address, audio, connected, name, headphones) = match read() {
        Ok(details) => details,
        Err(error) => {
            crate::debug::note(&format!(
                "audio Windows: no se pudo leer el dispositivo: {error}"
            ));
            return;
        }
    };
    if !audio {
        return;
    }
    if let Ok(id) = entry.Id() {
        state.addresses.insert(id.to_string(), address);
    }
    if !connected {
        if !state.tracker.enumerated {
            crate::debug::note(&format!(
                "audio Windows: emparejado, sin enlace activo: {name}"
            ));
        }
        state.disconnect(address, events);
        return;
    }
    let (rising, pairing) = state.tracker.update(address, true, true, Instant::now());
    if rising {
        crate::debug::note(&format!("audio Windows: conectado {name}"));
        let info = DeviceInfo {
            name: Some(name.clone()),
            address: Some(address),
            paired: true,
            service_uuids: Vec::new(),
        };
        if state.connected.is_empty() {
            let _ = events.send(Event::WindowsAudio(Some((info.clone(), headphones))));
        }
        #[cfg(feature = "connection-events")]
        if let Some(first_pairing) = pairing {
            let _ = events.send(Event::DeviceConnected {
                name: name.clone(),
                address,
                family: AudioFamily::classify(&info),
                battery: None,
                anc_mode: None,
                first_pairing,
                headphones,
            });
        }
        let _ = pairing;
        state.connected.push((info, headphones));
        retry.notify_one();
    }
}

pub(super) struct Observer {
    watcher: DeviceWatcher,
    added: i64,
    updated: i64,
    removed: i64,
    enumerated: i64,
}

impl Observer {
    pub(super) fn start(
        events: UnboundedSender<Event>,
        retry: Arc<Notify>,
    ) -> windows::core::Result<Self> {
        let selector = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
        let properties =
            windows_collections::IIterable::<HSTRING>::from(vec![HSTRING::from(CONNECTED)]);
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &selector,
            &properties,
            DeviceInformationKind::AssociationEndpoint,
        )?;
        let state = Arc::new(Mutex::new(State::default()));
        let added_state = state.clone();
        let added_events = events.clone();
        let added_retry = retry.clone();
        let added = watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
            move |_, entry| {
                let entry = entry.ok()?;
                if let Ok(mut state) = added_state.lock() {
                    report(&mut state, entry, &added_events, &added_retry);
                    state.entries.insert(entry.Id()?.to_string(), entry.clone());
                }
                Ok(())
            },
        ))?;
        let updated_state = state.clone();
        let updated_events = events.clone();
        let updated = watcher.Updated(&TypedEventHandler::<
            DeviceWatcher,
            DeviceInformationUpdate,
        >::new(move |_, update| {
            let update = update.ok()?;
            if let Ok(mut state) = updated_state.lock() {
                if let Some(entry) = state.entries.get(&update.Id()?.to_string()).cloned() {
                    entry.Update(update)?;
                    report(&mut state, &entry, &updated_events, &retry);
                }
            }
            Ok(())
        }))?;
        let removed_state = state.clone();
        let removed = watcher.Removed(&TypedEventHandler::<
            DeviceWatcher,
            DeviceInformationUpdate,
        >::new(move |_, update| {
            if let Ok(mut state) = removed_state.lock() {
                let id = update.ok()?.Id()?.to_string();
                state.entries.remove(&id);
                if let Some(address) = state.addresses.remove(&id) {
                    state.disconnect(address, &events);
                }
            }
            Ok(())
        }))?;
        let enumerated = watcher.EnumerationCompleted(&TypedEventHandler::<
            DeviceWatcher,
            IInspectable,
        >::new(move |_, _| {
            if let Ok(mut state) = state.lock() {
                state.tracker.enumerated = true;
            }
            Ok(())
        }))?;
        let observer = Self {
            watcher,
            added,
            updated,
            removed,
            enumerated,
        };
        observer.watcher.Start()?;
        Ok(observer)
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        let _ = self.watcher.Stop();
        let _ = self.watcher.RemoveAdded(self.added);
        let _ = self.watcher.RemoveUpdated(self.updated);
        let _ = self.watcher.RemoveRemoved(self.removed);
        let _ = self.watcher.RemoveEnumerationCompleted(self.enumerated);
    }
}
