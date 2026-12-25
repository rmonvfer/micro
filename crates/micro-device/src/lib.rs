//! iOS Simulator and Android device discovery, streaming, input, and tool integration.

pub mod device;
pub mod device_hosts;

pub use device::*;
pub use device_hosts::SshDeviceHost;
