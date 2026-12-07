//! CopyClip core: everything that decides where a clip goes, with no Windows or device code.
//!
//! NOTE: Each module is a port of the Python module of the same purpose. docs/rust/ is the contract, and tests/vectors/ holds the shared tables both implementations replay.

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
