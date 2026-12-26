//! The crew of a thread: the subagents its agent called and the workflows it started. The panel
//! shows them as a workshop or along the hours, the conversation in a few lines. Styles:
//! `styles/crew.css`.
//!
//! [`order`], [`words`] and [`axis`] decide, without a browser. [`roster`] keeps a signal for
//! each member, and [`entry`] is the one way a member is drawn, whatever is around it.

mod ask;
mod axis;
mod block;
mod board;
mod entry;
mod member;
mod order;
mod panel;
mod roster;
mod time;
mod whole;
mod words;
mod workshop;

pub use block::Group;
pub use order::Place;
pub use panel::{AtWork, CrewPanel};
pub use roster::Roster;

use crate::app::App;
use crate::panel::Surface;
use rustycrew_proto::{CrewId, ThreadId};

/// Shows a member, or a workflow, in the panel.
fn open(app: App, thread: &ThreadId, id: CrewId) {
    app.review.go_to_crew(thread, Place::At(id));
    crate::panel::open(app, Surface::Crew);
}
