//! Other machines beside the one of the demo, one in each state that the list can show.

use super::asks_for;
use super::data::{DAY, HOUR, MINUTE};
use super::threads::thread;
use crate::app::App;
use crate::clock::now;
use crate::fleet::rows::{Glimpse, Standing};
use crate::fleet::{Fleet, pretend};
use rustycrew_proto::*;

/// Those of `&machines=1`.
pub fn fleet(app: App) -> Option<Fleet> {
    if !asks_for("machines") {
        return None;
    }
    let now = now();
    let glimpse = |id: &str, title: &str, project, age: Millis, live, edit: fn(&mut Thread)| {
        let mut thread = thread(now, id, "elsewhere", title);
        thread.last_activity_at = now - age;
        thread.last_user_message_at = Some(now - age);
        edit(&mut thread);
        Glimpse::of(&thread, Some(project), live)
    };
    let attic = [
        glimpse(
            "attic-1",
            "Migrate the photo archive",
            "Archive",
            3 * MINUTE,
            true,
            |thread| thread.status = ThreadStatus::NeedsApproval,
        ),
        glimpse(
            "attic-2",
            "Index the scanned letters",
            "Archive",
            12 * MINUTE,
            true,
            |thread| thread.status = ThreadStatus::Running,
        ),
        glimpse(
            "attic-3",
            "Nightly backup report",
            "Backups",
            5 * HOUR,
            true,
            |thread| thread.settled_at = Some(thread.last_activity_at),
        ),
    ];
    let studio = [
        glimpse(
            "studio-1",
            "Batch rename the takes of Tuesday",
            "Sound",
            26 * HOUR,
            false,
            |_| {},
        ),
        glimpse(
            "studio-2",
            "Loudness check before the export",
            "Sound",
            3 * DAY,
            false,
            |_| {},
        ),
    ];
    let known = |glimpses: Vec<Option<Glimpse>>| glimpses.into_iter().flatten().collect();
    Some(pretend(
        app,
        vec![
            ("Attic", Standing::Live, known(attic.into())),
            (
                "Studio",
                Standing::Offline(Some(now - DAY)),
                known(studio.into()),
            ),
            ("Laptop", Standing::Unapproved, Vec::new()),
            (
                "Garage",
                Standing::Silent(Some("Too many are connecting to Garage.".into())),
                Vec::new(),
            ),
        ],
    ))
}
