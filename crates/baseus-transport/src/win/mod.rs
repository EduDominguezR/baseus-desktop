#[cfg(feature = "airpods")]
mod aap_link;
mod audio;
pub mod ble;
mod connections;
#[cfg(feature = "airpods")]
mod proximity;
mod rfcomm;

pub use ble::run;
