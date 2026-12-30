use headphone_driver_api::{
    Channel, DeviceInfo, DriverRegistry, Outgoing, Transport, Uuid, RFCOMM_SPP,
};
use tokio::sync::mpsc::UnboundedSender;
use windows::core::GUID;
use windows::Devices::Bluetooth::Rfcomm::RfcommServiceId;
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothDevice, BluetoothError};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Networking::Sockets::StreamSocket;
use windows::Storage::Streams::{DataReader, DataWriter, InputStreamOptions};

use crate::{FrameWriter, TransportError};

pub(super) fn find(
    registry: &DriverRegistry,
    notifications: &UnboundedSender<Vec<u8>>,
    gone: &UnboundedSender<()>,
) -> Result<Option<(Connection, DeviceInfo)>, TransportError> {
    if !registry
        .drivers()
        .any(|driver| driver.transport().is_rfcomm())
    {
        return Ok(None);
    }

    let selector = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
    let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
    let mut last_error = None;
    for entry in devices {
        let mut info = DeviceInfo {
            name: Some(entry.Name()?.to_string()),
            paired: entry.Pairing()?.IsPaired()?,
            address: None,
            service_uuids: Vec::new(),
        };
        let Some(Transport::Rfcomm { service }) = registry.resolve(&info).map(|d| d.transport())
        else {
            continue;
        };
        let device = BluetoothDevice::FromIdAsync(&entry.Id()?)?.join()?;
        info.address = Some(device.BluetoothAddress()?);
        info.service_uuids.push(service);
        match Connection::open(&device, service, notifications.clone(), gone.clone()) {
            Ok(connection) => return Ok(Some((connection, info))),
            Err(TransportError::NotFound) => {}
            Err(error) => last_error = Some(error),
        }
    }
    last_error.map_or(Ok(None), Err)
}

pub(super) struct Connection {
    socket: StreamSocket,
    writer: DataWriter,
    read_task: tokio::task::JoinHandle<()>,
}

impl Connection {
    fn open(
        device: &BluetoothDevice,
        uuid: Uuid,
        notifications: UnboundedSender<Vec<u8>>,
        gone: UnboundedSender<()>,
    ) -> Result<Self, TransportError> {
        let id = if uuid == RFCOMM_SPP {
            RfcommServiceId::FromShortId(0x1101)?
        } else {
            RfcommServiceId::FromUuid(GUID::from_u128(uuid.as_u128()))?
        };
        let result = device
            .GetRfcommServicesForIdWithCacheModeAsync(&id, BluetoothCacheMode::Uncached)?
            .join()?;
        match result.Error()? {
            BluetoothError::Success => {}
            BluetoothError::DeviceNotConnected => return Err(TransportError::NotFound),
            BluetoothError::RadioNotAvailable => return Err(TransportError::RadioUnavailable),
            error => return Err(TransportError::WinRt(format!("{error:?}"))),
        }
        let services = result.Services()?;
        if services.Size()? == 0 {
            return Err(TransportError::NotFound);
        }
        let service = services.GetAt(0)?;
        let socket = StreamSocket::new()?;
        let host = service.ConnectionHostName()?;
        let port = service.ConnectionServiceName()?;
        socket
            .ConnectWithProtectionLevelAsync(&host, &port, service.ProtectionLevel()?)?
            .join()?;

        let reader = DataReader::CreateDataReader(&socket.InputStream()?)?;
        reader.SetInputStreamOptions(InputStreamOptions::Partial)?;
        let writer = DataWriter::CreateDataWriter(&socket.OutputStream()?)?;
        let read_task = tokio::spawn(async move {
            if let Err(error) = read(&reader, notifications).await {
                crate::debug::note(&format!("RFCOMM RX: {error}"));
            }
            let _ = gone.send(());
        });
        Ok(Self {
            socket,
            writer,
            read_task,
        })
    }
}

async fn read(
    reader: &DataReader,
    notifications: UnboundedSender<Vec<u8>>,
) -> windows::core::Result<()> {
    loop {
        let count = reader.LoadAsync(512)?.await?;
        if count == 0 {
            return Ok(());
        }
        let mut bytes = vec![0; count as usize];
        reader.ReadBytes(&mut bytes)?;
        if notifications.send(bytes).is_err() {
            return Ok(());
        }
    }
}

impl FrameWriter for Connection {
    fn write_frame(&self, frame: &Outgoing) -> Result<(), TransportError> {
        if frame.channel != Channel::Primary {
            return Err(TransportError::ServiceNotFound);
        }
        crate::traffic("TX", &frame.bytes);
        self.writer.WriteBytes(&frame.bytes)?;
        if self.writer.StoreAsync()?.join()? as usize != frame.bytes.len() {
            return Err(TransportError::Disconnected);
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.socket.Close();
        self.read_task.abort();
    }
}
