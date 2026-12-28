//! The experimental app: the same code built with the `experimental` feature
//! (`cargo xtask ipk --experimental`). It has its own app id, name and icon
//! (`crates/app/pkg-experimental`), so it installs beside the normal app, and shares no files with
//! it. Without the feature nothing here changes anything: a branch it was built from is merged as
//! it is.

/// This is the experimental app.
pub const EXPERIMENTAL: bool = cfg!(feature = "experimental");

pub const NAME: &str = if EXPERIMENTAL { "YouTube Ultra Experimental" } else { "YouTube Ultra" };

/// Shown at every start of the experimental app.
pub const NOTICE: &str = "Experimental version: some things may not work yet";
pub const NOTICE_MS: u32 = 7000;

/// The colour of its icon, on the wordmark's badge.
pub const COLOUR: [f32; 4] = [0.486, 0.227, 0.929, 1.0];

/// `tmp!("/name")`: a path in the app's folder under /tmp. Each app has its own: on a TV with only
/// Developer Mode they run as different users, and one could not write what the other made.
#[cfg(not(feature = "experimental"))]
#[cfg_attr(feature = "sim", allow(unused_macros))]
macro_rules! tmp {
    ($name:literal) => {
        concat!("/tmp/youtube-ultra", $name)
    };
}
#[cfg(feature = "experimental")]
#[cfg_attr(feature = "sim", allow(unused_macros))]
macro_rules! tmp {
    ($name:literal) => {
        concat!("/tmp/ytnative-experimental", $name)
    };
}
#[cfg_attr(feature = "sim", allow(unused_imports))]
pub(crate) use tmp;
