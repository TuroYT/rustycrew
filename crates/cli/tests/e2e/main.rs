//! The real `rustycrew` program, driven the way a browser drives it, with a scripted agent
//! that costs nothing.
//!
//! Every test has its own server on its own data folder and a free port. Nothing sleeps
//! for a fixed time: tests wait for what they need to see, with a generous deadline.
//!
//! Not on macOS, which does not tell which agents outlived a killed server.
#![cfg(any(target_os = "linux", windows))]

mod harness;

mod attachments;
mod browser;
mod connect;
mod conversation;
mod crash;
mod delegation;
mod devices;
mod dictation;
mod field;
mod limits;
mod pages;
mod projects;
#[cfg(unix)]
mod pulls;
mod queue;
mod schedules;
mod sessions;
mod startup;
mod stream;
mod terminals;
#[cfg(unix)]
mod trust;
mod ultracode;
