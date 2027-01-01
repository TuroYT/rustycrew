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
use rustycrew_i18n::t;
use rustycrew_proto::{CrewId, ThreadId};

/// Shows a member, or a workflow, in the panel.
fn open(app: App, thread: &ThreadId, id: CrewId) {
    if app.commands.is_beside() {
        // The panel holds the crew of the thread, and this is another one.
        return app.ui.toasts.info(t!(
            "The crew panel is about the thread. What a side conversation started shows here only.",
            "Le panneau Crew concerne le fil. Ce qu’une conversation à côté a lancé ne se voit qu’ici."
        ));
    }
    app.review.go_to_crew(thread, Place::At(id));
    crate::panel::open(app, Surface::Crew);
}
