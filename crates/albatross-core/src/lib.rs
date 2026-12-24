//! Albatross refresh-control core.
//!
//! This crate is pure Rust: it contains domain types, the refresh-rate
//! decision engine, hysteresis logic, and a clock-injected debounce
//! helper. It has no OS or UI dependencies.

pub mod config;
pub mod debounce;
pub mod rules;
pub mod state;
