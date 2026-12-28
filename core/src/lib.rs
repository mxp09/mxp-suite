//! Motor de MXP: todo lo que se hace con archivos y enlaces, sin ventanas.
//! Lo usan MXP Suite (src-tauri) y MXP Rueda (rueda).

pub mod download;
pub mod logs;
pub mod media;
pub mod net;
pub mod paths;
pub mod platform;
pub mod proc;
pub mod selftest;
pub mod store;
pub mod tools;
pub mod transcribe;
pub mod update;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
