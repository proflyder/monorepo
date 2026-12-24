#![forbid(unsafe_code)]

pub mod api;
pub mod app;
pub mod config;
pub mod domain;
pub mod health;
pub mod openai;
pub mod relay;
pub mod services;

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod duplicate_tests;
#[cfg(test)]
mod repair_tests;
#[cfg(test)]
mod voice_session_tests;
