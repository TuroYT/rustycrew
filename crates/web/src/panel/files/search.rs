//! Files of a workspace by a few letters of their name, asked from the server.

use super::text::query;
use crate::app::App;
use crate::panel::Latest;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::FilesSearch;
use rustycrew_proto::{ProjectId, ThreadId};
use std::time::Duration;

/// Long enough not to ask at each letter of a fast typist.
const PAUSE: Duration = Duration::from_millis(110);

/// The paths that match, best first, or why there are none.
pub type Found = Option<Result<Vec<String>, String>>;

/// `Copy`: hand it to the field and to the list.
#[derive(Clone, Copy)]
pub struct Search {
    pub typed: RwSignal<String>,
    /// The part of `typed` that names a file.
    pub name: Memo<String>,
    /// The last answer, which stays while the next one is on its way. `None` before the
    /// first one, and without a name.
    pub found: RwSignal<Found>,
    pub asking: RwSignal<bool>,
    again: RwSignal<u32>,
}

impl Search {
    /// Looks in the workspace of the thread, or in the folder of the project without one.
    pub fn new(
        app: App,
        place: impl Fn() -> Option<(ProjectId, Option<ThreadId>)> + 'static,
        limit: u32,
    ) -> Self {
        let typed = RwSignal::new(String::new());
        let search = Self {
            typed,
            name: Memo::new(move |_| typed.with(|typed| query(typed).0.to_owned())),
            found: RwSignal::new(None),
            asking: RwSignal::new(false),
            again: RwSignal::new(0),
        };
        let latest = Latest::new();
        Effect::new(move || {
            let query = search.name.get();
            search.again.track();
            let ticket = latest.next();
            let place = untrack(&place).filter(|_| !query.is_empty());
            let Some((project_id, thread_id)) = place else {
                search.asking.set(false);
                return search.found.set(None);
            };
            search.asking.set(true);
            let ask = move || {
                if !latest.is(ticket) {
                    return;
                }
                let reply = app.net.call(FilesSearch {
                    project_id,
                    thread_id,
                    query,
                    limit,
                });
                spawn_local(async move {
                    let reply = reply.await;
                    if latest.is(ticket) {
                        search.asking.set(false);
                        search.found.set(Some(reply.map_err(|error| error.message)));
                    }
                });
            };
            set_timeout(ask, PAUSE);
        });
        search
    }

    pub fn refresh(self) {
        self.again.update(|times| *times += 1);
    }

    /// The line typed after the name.
    pub fn line(self) -> Option<u32> {
        self.typed.with_untracked(|typed| query(typed).1)
    }
}
