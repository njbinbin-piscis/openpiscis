#![recursion_limit = "512"]

// lib.rs — Tauri application library entry point.
// main.rs calls run() from here; this allows Tauri mobile targets to work.

pub mod app;
mod commands;
mod fish;
pub mod gateway;
pub mod headless_cli;
pub mod host;
pub mod llm_provider;

#[cfg(test)]
mod live_smoke;
pub mod lsp;
pub mod notify;
pub mod permissions;
mod piscis;
pub mod pool;
pub mod runtime;
mod skills;
pub mod store;
mod tools;

pub use app::run;
pub use store::AppState;
