//! Drivers compiled into this build, in registration order.

use std::sync::Arc;

use headphone_driver_api::DriverRegistry;

#[cfg(feature = "driver-generic")]
mod airoha;
#[cfg(feature = "driver-generic")]
mod huawei;
#[cfg(feature = "driver-generic")]
mod jieli;
#[cfg(feature = "driver-generic")]
mod oppo;

pub fn registry() -> Arc<DriverRegistry> {
    #[cfg_attr(
        not(any(
            feature = "driver-baseus",
            feature = "driver-tozo",
            feature = "driver-soundpeats",
            feature = "driver-generic"
        )),
        allow(unused_mut)
    )]
    let mut registry = DriverRegistry::new();
    #[cfg(feature = "driver-baseus")]
    registry.register(Box::new(baseus_protocol::adapter::BaseusDriver));
    #[cfg(feature = "driver-tozo")]
    registry.register(Box::new(tozo_driver::TozoDriver));
    #[cfg(feature = "driver-soundpeats")]
    registry.register(Box::new(soundpeats_driver::SoundpeatsDriver));
    #[cfg(feature = "driver-generic")]
    for service in [0xae00, 0xa002] {
        registry.register(Box::new(jieli::JieLiDriver { service }));
    }
    #[cfg(feature = "driver-generic")]
    registry.register(Box::new(soundpeats_driver::gaia::Air3Pro));
    #[cfg(feature = "driver-generic")]
    registry.register(Box::new(airoha::AirohaDriver));
    #[cfg(feature = "driver-generic")]
    registry.register(Box::new(oppo::OppoDriver));
    #[cfg(feature = "driver-generic")]
    registry.register(Box::new(huawei::HuaweiDriver));
    Arc::new(registry)
}
