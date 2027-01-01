//! The conversation.

mod ansi;
pub mod approval;
mod arrange;
pub mod chat;
pub mod code;
pub mod copy;
pub mod details;
pub mod editor;
mod export;
mod find;
mod header;
mod images;
pub mod markdown;
mod message;
mod minimap;
mod now;
mod output;
mod part;
mod patch;
mod plan;
mod queue;
mod rows;
mod scroll;
mod secret;
mod selection;
pub mod timeline;
mod tool;
mod turn;
pub mod view;
mod words;
pub mod work;

pub use now::stop;
pub(crate) use turn::quoted;
