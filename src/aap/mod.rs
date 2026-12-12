//! The AirPods control channel (AAP) over the optional bridge's named pipe.
pub mod packet;
mod bridge;

pub use bridge::session;
