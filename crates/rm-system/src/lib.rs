//! What the tools that run on a reMarkable tablet share about its system: rmTripletap, rmKeepAwake,
//! rmfakecloud-proxy-rs and rmLink each change files under `/etc` and depend on this crate, pinned to a commit, rather
//! than keep a copy of their own.
//!
//! [`persist`] makes a change to the tablet's system files last over a restart and take effect at once.

pub mod persist;
