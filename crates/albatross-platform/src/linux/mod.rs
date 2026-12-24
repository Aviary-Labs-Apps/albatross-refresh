//! Linux platform backends (task 04).
//!
//! This module tree is compiled only on Linux; the parent
//! declaration in `src/lib.rs` is gated with
//! `#[cfg(target_os = "linux")]`.

pub mod display;
pub mod upower;
