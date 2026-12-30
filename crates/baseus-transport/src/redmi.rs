//! Read-only model identification. RCSP authentication is not implemented.
//! Model names: https://github.com/Omega-Destroyer/PairFree/blob/67877f47ebce79ce2893799384f36ee48eb0e36e/docs/devices/xiaomi.md
//! Protocol requirements: https://github.com/creeperkafasi/redmi-buds-linux/blob/e8a9b48b7c15cd4a9dec2fc9d1779a7a1bafad6a/PROTOCOL.md

pub(crate) const MODELS: &[&str] = &[
    "Redmi Buds 6 Play",
    "Redmi Buds 6 Lite",
    "Redmi Buds 6 Active",
    "Redmi Buds 6",
    "Redmi Buds 6 Pro",
    "Redmi Buds 5",
    "Redmi Buds 5 Pro",
    "Redmi Buds 5 Pro Gaming",
    "Redmi Buds 4",
    "Redmi Buds 4 Pro",
    "Redmi Buds 4 Active",
    "Redmi Buds 4 Lite",
    "Redmi Buds 3",
    "Redmi Buds 3 Pro",
    "Redmi Buds 3 Lite",
    "Redmi Buds 8 Active",
    "Redmi Buds 8 Lite",
    "Redmi Buds 8",
    "Redmi Buds 8 Pro",
    "Xiaomi Buds 3",
    "Xiaomi Buds 3 Pro",
    "Xiaomi Buds 4",
    "Xiaomi Buds 4 Pro",
    "Xiaomi Buds 5",
    "Xiaomi Buds 5 Pro",
    "Xiaomi Buds 6",
    "Xiaomi Buds 6 Pro",
    "Xiaomi OpenWear Stereo",
    "Xiaomi OpenWear Stereo Pro",
    "POCO Buds Pro Genshin Impact",
    "POCO Pods",
    "Xiaomi Buds 3T Pro",
    "Xiaomi Buds 3 Star Wars",
    "Xiaomi Buds 5 Pro Wi-Fi",
    "REDMI Headphones Neo",
    "Xiaomi Clip",
];

pub(crate) fn matches_model(name: &str) -> bool {
    MODELS
        .iter()
        .any(|model| name.trim().eq_ignore_ascii_case(model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_only_catalogued_names() {
        for name in [" redmi buds 6 lite ", "Xiaomi OpenWear Stereo", "POCO Pods"] {
            assert!(matches_model(name));
        }
        for name in ["Redmi Buds 6 Lite LE", "Xiaomi Buds 50", "POCO", ""] {
            assert!(!matches_model(name));
        }
    }
}
