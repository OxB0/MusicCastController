//! Yamaha MusicCast control over the receiver's local HTTP interface.

mod api;
mod groups;
mod hub;

pub use api::{ApiError, Query};
pub use hub::{Device, DeviceState, Hub, HubEvent};
