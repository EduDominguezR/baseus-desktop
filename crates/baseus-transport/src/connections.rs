use std::collections::HashMap;
use std::time::{Duration, Instant};

const CONNECTION_DEBOUNCE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct Connections {
    pub(crate) enumerated: bool,
    devices: HashMap<u64, (bool, Option<Instant>, bool)>,
}

impl Connections {
    pub(crate) fn update(
        &mut self,
        address: u64,
        audio: bool,
        connected: bool,
        now: Instant,
    ) -> (bool, Option<bool>) {
        if !audio {
            return (false, None);
        }
        let first_pairing = self.enumerated && !self.devices.contains_key(&address);
        let state = self
            .devices
            .entry(address)
            .or_insert((false, None, first_pairing));
        let rising = connected && !state.0;
        state.0 = connected;
        if !self.enumerated || !rising {
            return (rising, None);
        }
        if state
            .1
            .is_some_and(|last| now.duration_since(last) < CONNECTION_DEBOUNCE)
        {
            return (true, None);
        }
        state.1 = Some(now);
        let first_pairing = state.2;
        state.2 = false;
        (true, Some(first_pairing))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_startup_non_audio_and_bounce_but_reports_pairing() {
        let mut tracker = Connections::default();
        let now = Instant::now();
        assert_eq!(tracker.update(1, true, true, now), (true, None));
        tracker.enumerated = true;
        assert_eq!(tracker.update(1, true, true, now), (false, None));
        assert_eq!(tracker.update(2, false, true, now), (false, None));
        assert_eq!(tracker.update(3, true, true, now), (true, Some(true)));
        assert_eq!(tracker.update(1, true, false, now), (false, None));
        assert_eq!(tracker.update(1, true, true, now), (true, Some(false)));
        tracker.update(1, true, false, now);
        assert_eq!(
            tracker.update(1, true, true, now + Duration::from_millis(2999)),
            (true, None)
        );
        tracker.update(1, true, false, now);
        assert_eq!(
            tracker.update(1, true, true, now + Duration::from_secs(3)),
            (true, Some(false))
        );
    }
}
