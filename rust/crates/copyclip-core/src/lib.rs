//! CopyClip core: everything that decides where a clip goes, with no Windows or device code.
//!
//! NOTE: The modules were ported from the Python hub, kept at git tag `archive/python-hub-final`.
//! NOTE: docs/rust/ is the behaviour contract, and tests/vectors/ holds tables recorded from the Python hub that the tests replay.

pub mod activity;
pub mod b64;
pub mod backup;
pub mod baseline;
pub mod config;
pub mod dedup;
pub mod domain;
pub mod fold;
pub mod folders;
pub mod fsutil;
pub mod hotkeys;
pub mod hub;
pub mod imagemeta;
pub mod model;
pub mod node;
pub mod outbox;
pub mod policy;
pub mod proto;
pub mod pyfmt;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
