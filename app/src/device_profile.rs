use baseus_transport::AudioFamily;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DeviceProfile {
    #[default]
    Generic,
    Pods,
    Replica,
    Redmi,
    Baseus,
    Headphones,
}

impl DeviceProfile {
    pub(crate) fn from_connection(
        family: AudioFamily,
        driver: &str,
        model: &str,
        headphones: bool,
    ) -> Self {
        match family {
            AudioFamily::AirPods => Self::Pods,
            AudioFamily::AirPodsLike => Self::Replica,
            AudioFamily::Redmi => Self::Redmi,
            AudioFamily::Standard
                if driver == "baseus"
                    || [
                        "Bass BP1 Pro",
                        "Bass BP1 Pro ANC",
                        "Baseus Bass BP1 Pro",
                        "Baseus Bass BP1 Pro ANC",
                    ]
                    .iter()
                    .any(|name| model.eq_ignore_ascii_case(name)) =>
            {
                Self::Baseus
            }
            AudioFamily::Standard if driver.is_empty() && headphones => Self::Headphones,
            AudioFamily::Standard => Self::Generic,
        }
    }
}
