//! The user's profiles: downloading subscriptions, and keeping them between runs.

mod download;
mod headers;
mod link;
mod store;

pub use download::{DownloadError, Subscription, complete, download};
pub use headers::Usage;
pub use link::{Link, LinkError};
pub use store::{Profile, ProfileId, Profiles, StoreError};
