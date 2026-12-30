use std::time::Duration;

pub(super) const OPEN: Duration = Duration::from_millis(600);
pub(super) const HOLD: Duration = Duration::from_secs(2);
pub(super) const CLOSE: Duration = Duration::from_millis(220);

pub(super) fn opening(elapsed: Duration) -> f32 {
    if elapsed >= OPEN {
        return 1.0;
    }
    // Unit step of an underdamped oscillator, with x(0) = x'(0) = 0.
    let time = elapsed.as_secs_f32();
    let (decay, frequency) = (9.0, 17.0);
    let (sin, cos) = (frequency * time).sin_cos();
    1.0 - (-decay * time).exp() * (cos + decay / frequency * sin)
}

pub(super) fn closing(elapsed: Duration) -> f32 {
    if elapsed >= CLOSE {
        return 0.0;
    }
    let time = elapsed.as_secs_f32() * 32.0;
    (1.0 + time) * (-time).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_and_stops() {
        assert_eq!(opening(Duration::ZERO), 0.0);
        assert!(opening(Duration::from_millis(185)) > 1.0);
        assert_eq!(opening(OPEN), 1.0);
        assert_eq!(closing(Duration::ZERO), 1.0);
        assert_eq!(closing(CLOSE), 0.0);
        assert_eq!(closing(HOLD), 0.0);
    }
}
