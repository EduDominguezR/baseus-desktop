//! SoundPEATS Air3 Pro: https://github.com/FoxLost/TWS-Macro-Control/blob/d26a15ae36d5f9969c6790557f0d9c01fd95ae3d/docs/gaia-protocol.md
//! Only the documented model is probed. GAIA and SPP alone do not identify it.

use headphone_driver_api::{Capabilities, DeviceInfo, Driver, Session, Transport, RFCOMM_SPP};

pub struct Air3Pro;

impl Driver for Air3Pro {
    fn id(&self) -> &'static str {
        "gaia"
    }
    fn model(&self) -> &'static str {
        "SoundPEATS Air3 Pro"
    }
    fn matches(&self, device: &DeviceInfo) -> bool {
        device
            .name
            .as_deref()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(self.model()))
    }
    fn transport(&self) -> Transport {
        Transport::Rfcomm {
            service: RFCOMM_SPP,
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn requires_response(&self) -> bool {
        true
    }
    fn create_session(&self, _: &DeviceInfo) -> Box<dyn Session> {
        Box::new(super::T3Session {
            probe_anc: true,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use headphone_driver_api::{AncMode, DeviceEvent, DeviceInfo, Driver, Request, SessionError};

    #[test]
    fn a_battery_response_does_not_enable_anc() {
        let device = DeviceInfo {
            name: Some("SoundPEATS Air3 Pro".into()),
            paired: true,
            address: Some(1),
            service_uuids: Vec::new(),
        };
        let mut session = super::Air3Pro.create_session(&device);
        assert_eq!(session.initial_frames().len(), 4);
        let set = Request::SetAnc {
            mode: AncMode::NoiseCancelling,
            level: None,
        };
        let mut identity = vec![0xff, 4, 0, 7, 0, 10, 0x83, 9, 0];
        identity.extend_from_slice(b"Air3Pr");
        assert!(session.feed(&identity).is_empty());
        assert!(session
            .feed(&[0xff, 4, 0, 2, 0, 10, 0x83, 6, 0, 100])
            .is_empty());
        let mut identity = vec![0xff, 4, 0, 11, 0, 10, 0x83, 9, 0];
        identity.extend_from_slice(b"Air3Pro_v1");
        assert!(session.feed(&identity).is_empty());
        assert!(!session
            .feed(&[0xff, 4, 0, 2, 0, 10, 0x83, 6, 0, 100])
            .is_empty());
        assert_eq!(session.encode(set), Err(SessionError::Unsupported));
        assert!(session
            .feed(&[0xff, 4, 0, 2, 0, 10, 0x83, 0x10, 1, 2])
            .is_empty());
        assert_eq!(
            session.feed(&[0xff, 4, 0, 2, 0, 10, 0x83, 0x10, 0, 2]),
            [
                DeviceEvent::AncControl(true),
                DeviceEvent::Anc(AncMode::Transparency)
            ]
        );
        assert_eq!(session.encode(set).unwrap().len(), 2);
    }
}
