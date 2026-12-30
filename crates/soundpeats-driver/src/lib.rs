//! Experimental T3 Pro driver. Wire format and captured replies:
//! <https://github.com/5h3rd1l/omapeats/tree/a9f869e6f67b45e7d620b0c79cfd4354ec57f225> (MIT).

use headphone_driver_api::{
    AncMode, BatteryReading, Capabilities, DeviceEvent, DeviceInfo, Driver, Outgoing, Request,
    Session, SessionError, Transport, RFCOMM_SPP,
};

const MODEL: &str = "SoundPEATS T3 Pro";
const LEFT: u16 = 0x0306;
const RIGHT: u16 = 0x0307;
const CASE: u16 = 0x0323;
const GET_MODE: u16 = 0x0310;
const SET_MODE: u16 = 0x0311;

#[cfg(feature = "gaia")]
pub mod gaia;

pub struct SoundpeatsDriver;

impl Driver for SoundpeatsDriver {
    fn id(&self) -> &'static str {
        "soundpeats"
    }

    fn model(&self) -> &'static str {
        MODEL
    }

    fn matches(&self, device: &DeviceInfo) -> bool {
        device
            .name
            .as_deref()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(MODEL))
    }

    fn transport(&self) -> Transport {
        Transport::Rfcomm {
            service: RFCOMM_SPP,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            anc_modes: Some(AncMode::UI_MODES.to_vec()),
            battery: Some(headphone_driver_api::BatteryCapabilities {
                left: true,
                right: true,
                case: true,
                ..Default::default()
            }),
            ..Capabilities::default()
        }
    }

    fn create_session(&self, _: &DeviceInfo) -> Box<dyn Session> {
        Box::new(T3Session::default())
    }
}

#[derive(Default)]
struct T3Session {
    pending: Vec<u8>,
    left: Option<BatteryReading>,
    right: Option<BatteryReading>,
    #[cfg(feature = "gaia")]
    probe_anc: bool,
    #[cfg(feature = "gaia")]
    model_confirmed: bool,
    #[cfg(feature = "gaia")]
    anc_seen: bool,
}

fn frame(command: u16, value: Option<u8>) -> Outgoing {
    let [high, low] = command.to_be_bytes();
    let mut bytes = vec![0xff, 4, 0, u8::from(value.is_some()), 0, 0x0a, high, low];
    bytes.extend(value);
    Outgoing::primary(bytes)
}

impl Session for T3Session {
    fn initial_frames(&mut self) -> Vec<Outgoing> {
        #[cfg(feature = "gaia")]
        if self.probe_anc {
            return [0x0309, LEFT, RIGHT, GET_MODE]
                .map(|command| frame(command, None))
                .into();
        }
        [LEFT, RIGHT, CASE, GET_MODE]
            .map(|command| frame(command, None))
            .into()
    }

    fn encode(&mut self, request: Request) -> Result<Vec<Outgoing>, SessionError> {
        #[cfg(feature = "gaia")]
        if self.probe_anc && !self.anc_seen {
            return Err(SessionError::Unsupported);
        }
        let mode = match request {
            Request::SetAnc {
                mode: AncMode::Off, ..
            } => 0,
            Request::SetAnc {
                mode: AncMode::NoiseCancelling,
                ..
            } => 1,
            Request::SetAnc {
                mode: AncMode::Transparency,
                ..
            } => 2,
            _ => return Err(SessionError::Unsupported),
        };
        Ok(vec![frame(SET_MODE, Some(mode)), frame(GET_MODE, None)])
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<DeviceEvent> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut remaining = self.pending.as_slice();
        while let Some(start) = remaining.iter().position(|&byte| byte == 0xff) {
            remaining = &remaining[start..];
            if remaining.len() < 8 {
                break;
            }
            if remaining[1] != 4 || remaining[2] > 1 || remaining[4..6] != [0, 0x0a] {
                remaining = &remaining[1..];
                continue;
            }
            let end = 8 + usize::from(remaining[3]);
            let frame_size = end + usize::from(remaining[2]);
            if remaining.len() < frame_size {
                break;
            }
            let command = u16::from_be_bytes([remaining[6], remaining[7]]);
            #[cfg(feature = "gaia")]
            if self.probe_anc && !self.model_confirmed {
                self.model_confirmed =
                    command == 0x8309 && remaining[8..end].starts_with(b"\0Air3Pro_");
                remaining = &remaining[frame_size..];
                continue;
            }
            if let [0, value] = remaining[8..end] {
                let battery = || {
                    Some(if value <= 100 {
                        BatteryReading::Percent(value)
                    } else {
                        BatteryReading::Unknown(value)
                    })
                };
                match command {
                    0x8306 => {
                        self.left = battery();
                        events.push(DeviceEvent::Battery {
                            left: self.left,
                            right: self.right,
                        });
                    }
                    0x8307 => {
                        self.right = battery();
                        events.push(DeviceEvent::Battery {
                            left: self.left,
                            right: self.right,
                        });
                    }
                    0x8323 => events.push(DeviceEvent::Case {
                        level: battery(),
                        charging: None,
                    }),
                    0x8310 => {
                        let mode = match value {
                            0 => AncMode::Off,
                            1 => AncMode::NoiseCancelling,
                            2 => AncMode::Transparency,
                            3 => AncMode::Adaptive,
                            other => AncMode::Custom(other),
                        };
                        #[cfg(feature = "gaia")]
                        if self.probe_anc && !self.anc_seen && mode.is_ui_mode() {
                            self.anc_seen = true;
                            events.push(DeviceEvent::AncControl(true));
                        }
                        events.push(DeviceEvent::Anc(mode));
                    }
                    _ => {}
                }
            }
            remaining = &remaining[frame_size..];
        }
        let keep = if remaining.first() == Some(&0xff) {
            remaining.len()
        } else {
            0
        };
        self.pending.drain(..self.pending.len() - keep);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODE_REPLY: [u8; 10] = [0xff, 4, 0, 2, 0, 10, 0x83, 0x10, 0, 2];
    const LEFT_REPLY: [u8; 10] = [0xff, 4, 0, 2, 0, 10, 0x83, 6, 0, 100];
    const CASE_REPLY: [u8; 10] = [0xff, 4, 0, 2, 0, 10, 0x83, 0x23, 0, 3];

    #[test]
    fn partial_and_glued_replies() {
        for split in 0..MODE_REPLY.len() {
            let mut session = T3Session::default();
            assert!(session.feed(&MODE_REPLY[..split]).is_empty());
            let mut chunk = MODE_REPLY[split..].to_vec();
            chunk.extend(LEFT_REPLY);
            chunk.extend(CASE_REPLY);
            assert_eq!(
                session.feed(&chunk),
                [
                    DeviceEvent::Anc(AncMode::Transparency),
                    DeviceEvent::Battery {
                        left: Some(BatteryReading::Percent(100)),
                        right: None
                    },
                    DeviceEvent::Case {
                        level: Some(BatteryReading::Percent(3)),
                        charging: None
                    },
                ]
            );
        }
    }

    #[test]
    fn anc_write_requires_readback_and_ignores_bad_status() {
        let mut session = T3Session::default();
        let requests = session
            .encode(Request::SetAnc {
                mode: AncMode::NoiseCancelling,
                level: None,
            })
            .unwrap();
        assert_eq!(requests[0].bytes, [0xff, 4, 0, 1, 0, 10, 3, 0x11, 1]);
        assert_eq!(requests[1].bytes, [0xff, 4, 0, 0, 0, 10, 3, 0x10]);
        for request in requests {
            assert!(session.feed(&request.bytes).is_empty());
        }
        let mut invalid = MODE_REPLY;
        invalid[8] = 1;
        assert!(session.feed(&invalid).is_empty());
        assert_eq!(
            session.feed(&[&[1, 0xff, 0][..], &MODE_REPLY].concat()),
            [DeviceEvent::Anc(AncMode::Transparency)]
        );
    }
}
