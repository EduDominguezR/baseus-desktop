//! WF-C700N exposes a Fast Pair Message Stream separately from the RACE
//! firmware service. Read only the documented battery stream.
//! https://github.com/andreabedini/overheard/blob/91b42ca704ab4ef070e442156f0f81210e5156cd/docs/protocol/06-airoha-channel.md
//! https://developers.google.com/nearby/fast-pair/specifications/extensions/messagestream

use headphone_driver_api::{
    BatteryReading, Capabilities, DeviceEvent, DeviceInfo, Driver, Outgoing, Request, Session,
    SessionError, Transport, Uuid,
};

pub struct AirohaDriver;

impl Driver for AirohaDriver {
    fn id(&self) -> &'static str {
        "airoha"
    }
    fn model(&self) -> &'static str {
        "WF-C700N"
    }
    fn matches(&self, info: &DeviceInfo) -> bool {
        info.name
            .as_deref()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(self.model()))
    }
    fn transport(&self) -> Transport {
        Transport::Rfcomm {
            service: Uuid::from_u128(0xdf21fe2c_2515_4fdb_8886_f12c4d67927c),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn requires_response(&self) -> bool {
        true
    }
    fn create_session(&self, _: &DeviceInfo) -> Box<dyn Session> {
        Box::new(FastPair::default())
    }
}

#[derive(Default)]
struct FastPair {
    pending: Vec<u8>,
}

impl Session for FastPair {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        Vec::new()
    }
    fn encode(&mut self, _: Request) -> Result<Vec<Outgoing>, SessionError> {
        Err(SessionError::Unsupported)
    }
    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let [group, code, hi, lo, ..] = self.pending.as_slice() {
            let size = usize::from(u16::from_be_bytes([*hi, *lo])) + 4;
            if size > 1024 {
                self.pending.clear();
                break;
            }
            let Some(payload) = self.pending.get(4..size) else {
                break;
            };
            if let (3, 3, [left, right, case]) = (*group, *code, payload) {
                let level = |byte: u8| {
                    let raw = byte & 0x7f;
                    (raw <= 100).then_some(BatteryReading::Percent(raw))
                };
                events.push(DeviceEvent::Battery {
                    left: level(*left),
                    right: level(*right),
                });
                events.push(DeviceEvent::Case {
                    level: level(*case),
                    charging: Some(case & 0x80 != 0),
                });
            }
            self.pending.drain(..size);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn battery_stream_is_read_only_and_preserves_unknown_values() {
        let mut session = FastPair::default();
        assert!(session.initial_frames().is_empty());
        assert!(session.feed(&[3, 3, 0]).is_empty());
        assert_eq!(
            session.feed(&[3, 84, 127, 0xc1]),
            [
                DeviceEvent::Battery {
                    left: Some(BatteryReading::Percent(84)),
                    right: None
                },
                DeviceEvent::Case {
                    level: Some(BatteryReading::Percent(65)),
                    charging: Some(true)
                },
            ]
        );
        assert_eq!(
            session.encode(Request::SetGameMode(true)),
            Err(SessionError::Unsupported)
        );
    }
}
