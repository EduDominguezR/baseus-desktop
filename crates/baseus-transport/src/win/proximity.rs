use tokio::sync::mpsc::UnboundedSender;
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataReader;

use crate::{airpods, Event};

pub(super) struct ProximityWatcher {
    watcher: BluetoothLEAdvertisementWatcher,
    token: i64,
}

impl ProximityWatcher {
    pub(super) fn start(
        address: u64,
        events: UnboundedSender<Event>,
    ) -> windows::core::Result<Self> {
        let watcher = BluetoothLEAdvertisementWatcher::new()?;
        let last = std::sync::Mutex::new(None);
        let handler = TypedEventHandler::<
            BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementReceivedEventArgs,
        >::new(move |_, args| {
            let args = args.ok()?;
            if args.BluetoothAddress()? != address {
                return Ok(());
            }
            for data in args.Advertisement()?.ManufacturerData()? {
                let company = data.CompanyId()?;
                let reader = DataReader::FromBuffer(&data.Data()?)?;
                let length = reader.UnconsumedBufferLength()?;
                if !(11..=31).contains(&length) {
                    continue;
                }
                let mut bytes = [0; 31];
                let bytes = &mut bytes[..length as usize];
                reader.ReadBytes(bytes)?;
                if let Some(reading) = airpods::parse(company, bytes) {
                    let Ok(mut last) = last.lock() else {
                        continue;
                    };
                    if *last != Some(reading) {
                        *last = Some(reading);
                        for event in reading.events() {
                            let _ = events.send(Event::Device(event));
                        }
                    }
                }
            }
            Ok(())
        });
        let token = watcher.Received(&handler)?;
        let guard = Self { watcher, token };
        guard.watcher.Start()?;
        Ok(guard)
    }
}

impl Drop for ProximityWatcher {
    fn drop(&mut self) {
        let _ = self.watcher.RemoveReceived(self.token);
        let _ = self.watcher.Stop();
    }
}
