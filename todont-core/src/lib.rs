//! The parts of todont that every frontend shares: the local task store,
//! due-date parsing, per-task alert settings, and the sync protocol
//! (wire format and client logic, minus the HTTP).
//!
//! Used by the `td` binary (CLI, TUI and server) and by the Android app's
//! JNI library, so nothing here may depend on a terminal, HTTP or the
//! config file.

pub mod alerts;
pub mod core;
pub mod db;
pub mod due;
pub mod proto;
pub mod schedule;
pub mod sync;
