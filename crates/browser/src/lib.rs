//! The browser that a thread and its agent share: one Chromium-family browser of the machine,
//! without a window, steered over the DevTools protocol.
//!
//! The protocol runs over two pipes that only this server and the browser hold, so no port is
//! opened to other programs. The browser ends when the pipes close, whatever ended the server.

pub mod address;
pub mod cdp;
pub mod find;
pub mod frames;
pub mod keys;
pub mod launch;
pub mod page;
pub mod tree;

pub use cdp::{Cdp, CdpError, Event};
pub use launch::{Launch, LaunchError, Running};
pub use page::Page;
