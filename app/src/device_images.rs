use eframe::egui::{self, Color32, TextureHandle};

use crate::device_profile::DeviceProfile;

#[derive(Default)]
pub(crate) struct DeviceImage(Option<(DeviceProfile, String, TextureHandle)>);

impl DeviceImage {
    pub(crate) fn texture(
        &mut self,
        ctx: &egui::Context,
        profile: DeviceProfile,
        model: &str,
    ) -> egui::TextureId {
        if let Some((cached, cached_model, texture)) = &self.0 {
            if *cached == profile && cached_model == model {
                return texture.id();
            }
        }
        let (name, mask): (&str, &[u8; 4096]) = match profile {
            DeviceProfile::Pods => (
                "airpods",
                include_bytes!("../../assets/devices/airpods.bin"),
            ),
            DeviceProfile::Replica | DeviceProfile::Generic => (
                "neutral-earbuds",
                include_bytes!("../../assets/devices/replica.bin"),
            ),
            DeviceProfile::Redmi => ("redmi", include_bytes!("../../assets/devices/redmi.bin")),
            DeviceProfile::Baseus => ("baseus", include_bytes!("../../assets/devices/baseus.bin")),
            DeviceProfile::Headphones => (
                "headphones",
                include_bytes!("../../assets/devices/generic.bin"),
            ),
        };
        let image = egui::ColorImage::new(
            [64, 64],
            mask.iter()
                .map(|&alpha| Color32::from_white_alpha(alpha))
                .collect(),
        );
        let texture = ctx.load_texture(
            format!("device-mask/{name}/{model}"),
            image,
            egui::TextureOptions::LINEAR,
        );
        let id = texture.id();
        self.0 = Some((profile, model.to_owned(), texture));
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use baseus_transport::AudioFamily;

    #[test]
    fn each_profile_loads_a_distinct_mask_and_clone_stays_neutral() {
        let ctx = egui::Context::default();
        let mut cache = DeviceImage::default();
        let ids = [
            DeviceProfile::from_connection(AudioFamily::AirPods, "", "", false),
            DeviceProfile::from_connection(AudioFamily::AirPodsLike, "", "", false),
            DeviceProfile::from_connection(AudioFamily::Redmi, "", "", false),
            DeviceProfile::from_connection(AudioFamily::Standard, "baseus", "", false),
            DeviceProfile::from_connection(AudioFamily::Standard, "", "unknown", true),
        ]
        .map(|profile| cache.texture(&ctx, profile, "fixture"));
        assert_eq!(
            ids.into_iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            5
        );
        assert_eq!(
            DeviceProfile::from_connection(AudioFamily::AirPodsLike, "", "AirPods Pro", true),
            DeviceProfile::Replica
        );
        let clone = cache.texture(&ctx, DeviceProfile::Replica, "AirPods Pro");
        assert_ne!(clone, ids[0]);
        assert_eq!(
            clone,
            cache.texture(&ctx, DeviceProfile::Replica, "AirPods Pro")
        );
        assert_ne!(
            clone,
            cache.texture(&ctx, DeviceProfile::Replica, "Otro clon")
        );
    }

    #[test]
    fn only_unrecognised_windows_headphones_use_a_headband() {
        let profile = |driver, model, headphones| {
            DeviceProfile::from_connection(AudioFamily::Standard, driver, model, headphones)
        };
        assert_eq!(profile("", "Unknown", false), DeviceProfile::Generic);
        assert_eq!(profile("", "Unknown", true), DeviceProfile::Headphones);
        assert_eq!(profile("tozo", "NC20 Pro", true), DeviceProfile::Generic);
        assert_eq!(
            profile("", "Baseus Bass BP1 Pro", true),
            DeviceProfile::Baseus
        );
        assert_ne!(
            include_bytes!("../../assets/devices/replica.bin"),
            include_bytes!("../../assets/devices/airpods.bin")
        );
    }
}
