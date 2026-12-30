//! OnePlus Buds 4 TL protocol, using wire facts from QuickBuds (GPL-3.0).
//! https://github.com/spizganed/QuickBuds/blob/4c593a31a89005b0e9c334776f374cc2390a06bc/docs/OPPO-PROTOCOL.md

use headphone_driver_api::{
    AncMode, BatteryReading, Capabilities, DeviceEvent, DeviceInfo, Driver, Outgoing, Request,
    Session, SessionError, Transport, Uuid,
};

const MODEL: &str = "OnePlus Buds 4";

pub struct OppoDriver;

impl Driver for OppoDriver {
    fn id(&self) -> &'static str {
        "oppo"
    }
    fn model(&self) -> &'static str {
        MODEL
    }
    fn matches(&self, info: &DeviceInfo) -> bool {
        info.name
            .as_deref()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(MODEL))
    }
    fn transport(&self) -> Transport {
        Transport::Rfcomm {
            service: Uuid::from_u128(0x0000079a_d102_11e1_9b23_00025b00a5a5),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn requires_response(&self) -> bool {
        true
    }
    fn create_session(&self, _: &DeviceInfo) -> Box<dyn Session> {
        Box::new(Tl::default())
    }
}

#[derive(Default)]
struct Tl {
    incoming: Vec<u8>,
    handshake: bool,
    model_confirmed: bool,
    anc_supported: bool,
    anc_seen: bool,
}

fn frame(command: u16, seq: u8, payload: &[u8]) -> Outgoing {
    let [lo, hi] = command.to_le_bytes();
    let len = payload.len() as u8;
    let mut bytes = vec![0xaa, 7 + len, 0, 0, lo, hi, seq, len, 0];
    bytes.extend_from_slice(payload);
    Outgoing::primary(bytes)
}

impl Session for Tl {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        vec![
            frame(0x0100, 1, &[]),
            frame(0x0103, 5, &[]),
            frame(0x0106, 2, &[]),
            frame(0x010c, 3, &[1, 1]),
        ]
    }

    fn encode(&mut self, request: Request) -> Result<Vec<Outgoing>, SessionError> {
        if !self.anc_seen {
            return Err(SessionError::Unsupported);
        }
        let Request::SetAnc { mode, .. } = request else {
            return Err(SessionError::Unsupported);
        };
        let mask = match mode {
            AncMode::Off => 1,
            AncMode::NoiseCancelling => 2,
            AncMode::Transparency => 4,
            _ => return Err(SessionError::Unsupported),
        };
        Ok(vec![
            frame(0x0404, 4, &[1, 1, mask]),
            frame(0x010c, 3, &[1, 1]),
        ])
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent> {
        self.incoming.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(start) = self.incoming.iter().position(|&byte| byte == 0xaa) {
            self.incoming.drain(..start);
            let Some(&len) = self.incoming.get(1) else {
                return events;
            };
            if !(7..128).contains(&len) {
                self.incoming.remove(0);
                continue;
            }
            let size = 2 + usize::from(len);
            let Some(data) = self.incoming.get(2..size) else {
                return events;
            };
            if let [0, 0, lo, hi, seq, payload_lo, 0, payload @ ..] = data {
                if usize::from(*payload_lo) != payload.len() {
                    self.incoming.drain(..size);
                    continue;
                }
                match (u16::from_le_bytes([*lo, *hi]), *seq, payload) {
                    (0x8100, 1, [0, _, second, ..]) => {
                        self.handshake = true;
                        self.anc_supported = second & 1 != 0;
                    }
                    (0x8103, 5, [0, 0x14, 0x54, 0x06, ..]) if self.handshake => {
                        self.model_confirmed = true;
                    }
                    (0x8106, 2, [0, count, pairs @ ..])
                        if self.model_confirmed && usize::from(*count) * 2 == pairs.len() =>
                    {
                        let mut levels = [None; 3];
                        let mut charging = None;
                        for [part, raw] in pairs.as_chunks::<2>().0.iter().copied() {
                            if (1..=3).contains(&part) && raw & 0x7f <= 100 {
                                levels[usize::from(part - 1)] =
                                    Some(BatteryReading::Percent(raw & 0x7f));
                                if part == 3 {
                                    charging = Some(raw & 0x80 != 0);
                                }
                            }
                        }
                        events.push(DeviceEvent::Battery {
                            left: levels[0],
                            right: levels[1],
                        });
                        events.push(DeviceEvent::Case {
                            level: levels[2],
                            charging,
                        });
                    }
                    (0x810c, 3, [0, 1, 1, raw @ ..])
                        if self.model_confirmed && self.anc_supported =>
                    {
                        let mask = match raw {
                            [lo] => u16::from(*lo),
                            [lo, hi] => u16::from_le_bytes([*lo, *hi]),
                            _ => 0,
                        };
                        let mode = match mask {
                            1 | 8 => Some(AncMode::Off),
                            2 | 16 | 32 | 64 | 128 => Some(AncMode::NoiseCancelling),
                            4 | 256 | 512 => Some(AncMode::Transparency),
                            2048 => Some(AncMode::Adaptive),
                            _ => None,
                        };
                        if let Some(mode) = mode {
                            if !self.anc_seen {
                                events.push(DeviceEvent::AncControl(true));
                            }
                            self.anc_seen = true;
                            events.push(DeviceEvent::Anc(mode));
                        }
                    }
                    _ => {}
                }
            }
            self.incoming.drain(..size);
        }
        self.incoming.clear();
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_reply_does_not_authorise_anc() {
        let mut session = Tl::default();
        let request = Request::SetAnc {
            mode: AncMode::Off,
            level: None,
        };
        let battery = frame(0x8106, 2, &[0, 2, 1, 84, 3, 0xbe]).bytes;
        let mode = frame(0x810c, 3, &[0, 1, 1, 8]).bytes;
        assert!(session.feed(&battery).is_empty());
        assert!(session.feed(&mode).is_empty());
        let handshake = frame(0x8100, 1, &[0, 0xff, 0x77]).bytes;
        assert!(session.feed(&handshake[..4]).is_empty());
        assert!(session.feed(&handshake[4..]).is_empty());
        assert!(session.feed(&battery).is_empty());
        assert!(session
            .feed(&frame(0x8103, 5, &[0, 0x14, 0x54, 0x06]).bytes)
            .is_empty());
        assert!(!session.feed(&battery).is_empty());
        assert_eq!(session.encode(request), Err(SessionError::Unsupported));
        assert_eq!(
            session.feed(&mode),
            [
                DeviceEvent::AncControl(true),
                DeviceEvent::Anc(AncMode::Off)
            ]
        );
        let frames = session.encode(request).unwrap();
        assert_eq!(frames[0].bytes, [0xaa, 0x0a, 0, 0, 4, 4, 4, 3, 0, 1, 1, 1]);
        assert_eq!(frames[1].bytes, frame(0x010c, 3, &[1, 1]).bytes);
    }
}
