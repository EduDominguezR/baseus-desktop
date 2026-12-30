//! Client for a previously installed LibrePodsAAP interface. ABI reference:
//! https://github.com/arctumn/librepods/blob/857ff335b58fa35b3a76fb24d58d773f33acff29/crossplatform/windows/drivers/aap/LibrePodsAAP.h
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};

use headphone_driver_api::{DeviceEvent, Request as DriverRequest};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::IO::DeviceIoControl;

use crate::{aap, Event, Request};

const INTERFACE: GUID = GUID::from_u128(0xc0ffee00_1337_4a5b_9e6f_a1b2c3d4e5f6);
const CONNECT: u32 = control(0x800);
const DISCONNECT: u32 = control(0x801);
const SEND: u32 = control(0x802);
const RECEIVE: u32 = control(0x803);
const STATUS: u32 = control(0x804);

const fn control(function: u32) -> u32 {
    (0x8000 << 16) | (function << 2)
}

struct Link(File);

impl Drop for Link {
    fn drop(&mut self) {
        let _ = ioctl(&self.0, DISCONNECT, &[], &mut []);
    }
}

fn matching_interface(address: u64) -> Option<String> {
    let mut length = 0;
    // SAFETY: CfgMgr32 writes the count and then at most the supplied slice.
    if unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut length,
            &INTERFACE,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    } != CR_SUCCESS
        || length <= 1
    {
        return None;
    }
    let mut paths = vec![0u16; length as usize];
    if unsafe {
        CM_Get_Device_Interface_ListW(
            &INTERFACE,
            PCWSTR::null(),
            &mut paths,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    } != CR_SUCCESS
    {
        return None;
    }
    let mac = format!("{address:012x}");
    paths
        .split(|&item| item == 0)
        .map(String::from_utf16_lossy)
        .find(|path| {
            path.to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_hexdigit())
                .any(|part| part == mac)
        })
}

fn ioctl(file: &File, code: u32, input: &[u8], output: &mut [u8]) -> windows::core::Result<usize> {
    let mut count = 0;
    // SAFETY: the file owns a synchronous handle; the buffers live through the call.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            (!input.is_empty()).then_some(input.as_ptr().cast()),
            input.len() as u32,
            (!output.is_empty()).then_some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut count),
            None,
        )?;
    }
    Ok(count as usize)
}

pub(super) fn run(
    address: u64,
    events: UnboundedSender<Event>,
    mut requests: UnboundedReceiver<Request>,
) {
    run_link(address, &events, &mut requests);
    let _ = events.send(Event::Device(DeviceEvent::AncControl(false)));
}

fn run_link(
    address: u64,
    events: &UnboundedSender<Event>,
    requests: &mut UnboundedReceiver<Request>,
) {
    let Some(link) = open(address) else { return };
    let mut anc_ready = false;
    let mut got_reply = false;
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut buffer = [0; 1024];
    loop {
        match requests.try_recv() {
            Ok(Request::Send(DriverRequest::SetAnc { mode, .. })) if anc_ready => {
                if let Some(packet) = aap::set_mode(mode) {
                    crate::traffic("TX", &packet);
                    if ioctl(&link.0, SEND, &packet, &mut []).is_err() {
                        return;
                    }
                }
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return,
            _ => {}
        }
        let result = ioctl(&link.0, RECEIVE, &250u32.to_le_bytes(), &mut buffer);
        let parsed = match result {
            Ok(n) => {
                let Some(bytes) = buffer.get(..n) else { return };
                crate::traffic("RX", bytes);
                aap::events(bytes)
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                let mut status = [0; 12];
                if !ioctl(&link.0, STATUS, &[], &mut status)
                    .is_ok_and(|n| n == status.len() && status.starts_with(&[2, 0, 0, 0]))
                {
                    return;
                }
                Vec::new()
            }
        };
        for event in parsed {
            got_reply = true;
            if matches!(event, DeviceEvent::Anc(_)) {
                if !anc_ready {
                    let _ = events.send(Event::Device(DeviceEvent::AncControl(true)));
                }
                anc_ready = true;
            }
            if events.send(Event::Device(event)).is_err() {
                return;
            }
        }
        if !got_reply && Instant::now() >= deadline {
            return;
        }
    }
}

fn open(address: u64) -> Option<Link> {
    let path = matching_interface(address)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
        .ok()?;
    let mut status = [0; 12];
    // Avoid taking over a session already owned by another application.
    if ioctl(&file, STATUS, &[], &mut status).ok()? != status.len() || status[..4] != [0; 4] {
        return None;
    }
    let mut input = [0; 10];
    input[..8].copy_from_slice(&address.to_le_bytes());
    input[8..].copy_from_slice(&aap::PSM.to_le_bytes());
    let mut output = [0; 8];
    if ioctl(&file, CONNECT, &input, &mut output).ok()? != output.len() || output[..4] == [0; 4] {
        return None;
    }
    let link = Link(file);
    for packet in aap::INIT {
        crate::traffic("TX", packet);
        ioctl(&link.0, SEND, packet, &mut []).ok()?;
    }
    Some(link)
}
