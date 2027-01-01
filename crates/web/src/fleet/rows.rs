//! The threads of several machines as one list. No browser in here: all of it is tested on the
//! host.

use crate::fuzzy;
use crate::net::Connection;
use crate::sidebar::search::{EXCERPT, excerpt};
use crate::sidebar::status::since;
use crate::state::sidebar::{Label, settled_time};
use crate::thread_actions::shorten;
use rustycrew_proto::rpc::SearchHit;
use rustycrew_proto::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// Threads of a machine that this browser remembers, for when it is away.
pub const MOST_KEPT: usize = 60;
/// Letters of a title that are remembered.
const TITLE: usize = 200;
/// Threads listed at first, and added by "Show more".
pub const FIRST: usize = 50;
const MOST_FOUND: usize = 50;

/// What the list of all machines shows of a thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glimpse {
    pub id: ThreadId,
    pub title: String,
    /// The name of its project, empty when it has none.
    pub project: String,
    pub branch: Option<String>,
    /// The number of its pull request.
    pub pr: Option<u64>,
    /// When something last happened in it.
    pub at: Millis,
    /// When the user last wrote in it, which sorts the list.
    pub sent: Millis,
    pub settled: bool,
    /// Listed at rest. The others are found by searching.
    pub listed: bool,
    /// What it does and since when. Only a machine that is connected can tell.
    #[serde(skip)]
    pub label: Option<(Label, Millis)>,
}

impl Glimpse {
    /// `None` for a thread that no list shows.
    pub fn of(thread: &Thread, project: Option<&str>, live: bool) -> Option<Self> {
        if thread.archived_at.is_some() {
            return None;
        }
        let label = Label::of(thread)
            .filter(|_| live)
            .map(|label| (label, since(thread)));
        // A side conversation is found in its thread, but what waits for the user always shows.
        if thread.is_side() && !label.is_some_and(|(label, _)| label.needs_user()) {
            return None;
        }
        let settled = thread.settled_at.is_some();
        Some(Self {
            id: thread.id.clone(),
            title: thread.title.clone(),
            project: project.unwrap_or_default().to_owned(),
            branch: thread.workspace.branch.clone(),
            pr: thread.pull_request.as_ref().map(|pr| pr.number),
            at: if settled {
                settled_time(thread)
            } else {
                thread.last_activity_at
            },
            sent: thread.last_user_message_at.unwrap_or(thread.created_at),
            settled,
            listed: !settled && !thread.is_snoozed() && thread.parent().is_none(),
            label,
        })
    }

    pub fn needs_user(&self) -> bool {
        self.label.is_some_and(|(label, _)| label.needs_user())
    }
}

/// What is remembered of a machine: its latest threads, without what they do.
pub fn to_keep(mut all: Vec<Glimpse>) -> Vec<Glimpse> {
    all.sort_by(|a, b| (!a.listed, Reverse(a.at), &a.id).cmp(&(!b.listed, Reverse(b.at), &b.id)));
    all.truncate(MOST_KEPT);
    for glimpse in &mut all {
        glimpse.title = shorten(&glimpse.title, TITLE);
        glimpse.label = None;
    }
    all
}

/// The threads of one machine, and how it is called.
#[derive(Clone, Debug, PartialEq)]
pub struct Threads {
    pub machine: String,
    pub name: String,
    pub glimpses: Vec<Glimpse>,
}

/// A thread of one of the machines. Two machines may use the same id for a thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub machine: String,
    pub name: String,
    pub glimpse: Glimpse,
}

impl Row {
    fn new(threads: &Threads, glimpse: &Glimpse) -> Self {
        Self {
            machine: threads.machine.clone(),
            name: threads.name.clone(),
            glimpse: glimpse.clone(),
        }
    }

    pub fn key(&self) -> (String, ThreadId) {
        (self.machine.clone(), self.glimpse.id.clone())
    }
}

/// One list: what waits for the user first, then by the last message they sent.
pub fn merge(machines: &[Threads]) -> Vec<Row> {
    let mut rows: Vec<Row> = machines
        .iter()
        .flat_map(|threads| {
            let listed = threads.glimpses.iter();
            // What waits for an answer shows, even below another thread.
            let listed = listed.filter(|glimpse| glimpse.listed || glimpse.needs_user());
            listed.map(|glimpse| Row::new(threads, glimpse))
        })
        .collect();
    rows.sort_by(|a, b| {
        let key = |row: &Row| (!row.glimpse.needs_user(), Reverse(row.glimpse.sent));
        (key(a), &a.machine, &a.glimpse.id).cmp(&(key(b), &b.machine, &b.glimpse.id))
    });
    rows
}

/// A thread that matches a search.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub row: Row,
    /// Characters of the title to mark.
    pub chars: Vec<usize>,
    /// The text of a message that matches.
    pub excerpt: Option<String>,
}

/// Titles, projects, branches, pull requests and machines that match, then messages. `hits` has
/// what each machine found in its messages.
pub fn search(
    query: &str,
    machines: &[Threads],
    hits: &BTreeMap<String, Vec<SearchHit>>,
) -> Vec<Found> {
    let mut all: Vec<Row> = machines
        .iter()
        .flat_map(|threads| {
            let glimpses = threads.glimpses.iter();
            glimpses.map(|glimpse| Row::new(threads, glimpse))
        })
        .collect();
    all.sort_by_key(|row| Reverse(row.glimpse.at));
    let text = |row: &&Row| {
        let Glimpse {
            title,
            project,
            branch,
            pr,
            ..
        } = &row.glimpse;
        let branch = branch.as_deref().unwrap_or_default();
        let pr = pr.map(|number| format!("#{number}")).unwrap_or_default();
        format!("{title} {project} {branch} {pr} {}", row.name)
    };
    let mut found: Vec<Found> = fuzzy::rank(query, &all, text)
        .into_iter()
        .take(MOST_FOUND)
        .map(|(row, matched)| {
            let length = row.glimpse.title.chars().count();
            // What follows the title in the text is not shown with it.
            let chars = matched.chars.into_iter();
            Found {
                chars: chars.filter(|&at| at < length).collect(),
                excerpt: None,
                row: row.clone(),
            }
        })
        .collect();
    for (machine, hits) in hits {
        for hit in hits {
            let is_it = |row: &Row| row.machine == *machine && row.glimpse.id == hit.thread_id;
            let words = (!hit.snippet.trim().is_empty()).then(|| excerpt(&hit.snippet, EXCERPT));
            if let Some(known) = found.iter_mut().find(|found| is_it(&found.row)) {
                known.excerpt = known.excerpt.take().or(words);
            } else if let Some(row) = all.iter().find(|row| is_it(row)) {
                found.push(Found {
                    row: row.clone(),
                    chars: Vec::new(),
                    excerpt: words,
                });
            }
        }
    }
    found
}

/// How things stand with a machine, as one reads it beside its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    Live,
    Connecting,
    /// This browser has no network.
    NoNetwork,
    /// The machine is off, or has no network. With when it was last there.
    Offline(Option<Millis>),
    /// The machine has not approved this browser, or no longer.
    Unapproved,
    /// The machine takes no browsers through Connect.
    Barred,
    /// This side has to be updated first.
    Outdated(Side),
    /// It should be there and does not answer, with the reason if there is one.
    Silent(Option<String>),
}

impl Standing {
    /// `away` is what the Connect server says: when it last saw a machine that is not there.
    pub fn of(
        connection: &Connection,
        away: Option<Option<Millis>>,
        problem: Option<&str>,
    ) -> Self {
        match (connection, away) {
            // The list may be a moment late.
            (Connection::Live, _) => Self::Live,
            (Connection::Offline, _) => Self::NoNetwork,
            (_, Some(last_seen)) => Self::Offline(last_seen),
            (Connection::Connecting, None) => Self::Connecting,
            (Connection::Unpaired, None) => Self::Unapproved,
            (Connection::Barred, None) => Self::Barred,
            (Connection::Incompatible(old), None) => Self::Outdated(*old),
            (Connection::Waiting { .. } | Connection::Retrying, None) => {
                Self::Silent(problem.map(str::to_owned))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;

    fn glimpse(id: &str, sent: Millis) -> Glimpse {
        let mut thread = thread(id, "p");
        thread.last_user_message_at = Some(sent);
        thread.last_activity_at = sent;
        Glimpse::of(&thread, Some("Shop"), true).unwrap()
    }

    fn waiting(id: &str, sent: Millis) -> Glimpse {
        Glimpse {
            label: Some((Label::Approval, sent)),
            ..glimpse(id, sent)
        }
    }

    fn machine(id: &str, glimpses: Vec<Glimpse>) -> Threads {
        Threads {
            machine: id.into(),
            name: format!("The {id}"),
            glimpses,
        }
    }

    fn keys(rows: &[Row]) -> Vec<(&str, &str)> {
        rows.iter()
            .map(|row| (row.machine.as_str(), row.glimpse.id.as_str()))
            .collect()
    }

    #[test]
    fn what_waits_comes_first_whatever_its_machine() {
        let rows = merge(&[
            machine("desk", vec![glimpse("a", 30), waiting("b", 1)]),
            machine("attic", vec![glimpse("c", 20), glimpse("a", 30)]),
        ]);
        // The same id on two machines is two threads, in an order that does not change.
        assert_eq!(
            keys(&rows),
            [("desk", "b"), ("attic", "a"), ("desk", "a"), ("attic", "c")]
        );
        assert!(merge(&[]).is_empty());
        assert!(merge(&[machine("desk", Vec::new())]).is_empty());
    }

    #[test]
    fn what_was_put_aside_is_only_found_by_searching() {
        let of = |edit: fn(&mut Thread)| {
            let mut thread = thread("a", "p");
            thread.title = "Fix the login".into();
            edit(&mut thread);
            Glimpse::of(&thread, None, true)
        };
        assert_eq!(of(|t| t.archived_at = Some(1)), None);
        for aside in [
            of(|t| t.settled_at = Some(1)),
            of(|t| t.snoozed_until = Some(1)),
        ] {
            let machines = [machine("desk", vec![aside.unwrap()])];
            assert!(merge(&machines).is_empty());
            assert_eq!(search("login", &machines, &BTreeMap::new()).len(), 1);
        }
    }

    #[test]
    fn a_side_conversation_only_shows_while_it_waits_for_the_user() {
        let mut side = thread("s", "p");
        side.origin = Some(ThreadOrigin {
            kind: OriginKind::Side,
            thread_id: Some("a".into()),
        });
        assert_eq!(Glimpse::of(&side, None, true), None);
        side.status = ThreadStatus::NeedsApproval;
        assert_eq!(Glimpse::of(&side, None, false), None);
        let waits = Glimpse::of(&side, None, true).unwrap();
        assert_eq!(merge(&[machine("desk", vec![waits])]).len(), 1);
    }

    #[test]
    fn a_machine_that_is_not_connected_does_not_say_what_its_threads_do() {
        let mut thread = thread("a", "p");
        thread.status = ThreadStatus::NeedsApproval;
        let live = Glimpse::of(&thread, None, true).unwrap();
        assert!(live.needs_user());
        let lost = Glimpse::of(&thread, None, false).unwrap();
        assert_eq!(lost.label, None);
        let text = serde_json::to_string(&to_keep(vec![live])).unwrap();
        let kept: Vec<Glimpse> = serde_json::from_str(&text).unwrap();
        assert_eq!(kept, [lost]);
    }

    #[test]
    fn only_the_latest_threads_are_remembered() {
        for count in [0, 1, MOST_KEPT, MOST_KEPT + 1] {
            let all = (0..count).map(|n| glimpse(&format!("t{n}"), n as Millis));
            let kept = to_keep(all.collect());
            assert_eq!(kept.len(), count.min(MOST_KEPT));
            let latest = count.checked_sub(1).map(|n| n as Millis);
            assert_eq!(kept.first().map(|glimpse| glimpse.at), latest);
        }
        let mut settled = glimpse("old", 1_000);
        settled.listed = false;
        let kept = to_keep(vec![settled, glimpse("a", 1)]);
        assert_eq!(kept[0].id.as_str(), "a");
    }

    #[test]
    fn a_long_title_is_cut_between_letters() {
        let titled = |letters| Glimpse {
            title: "é".repeat(letters),
            ..glimpse("a", 1)
        };
        let kept = |letters| to_keep(vec![titled(letters)])[0].title.clone();
        assert_eq!(kept(TITLE), "é".repeat(TITLE));
        assert_eq!(kept(TITLE + 1), "é".repeat(TITLE - 1) + "…");
    }

    fn hit(id: &str, snippet: &str) -> SearchHit {
        SearchHit {
            thread_id: id.into(),
            title: String::new(),
            project_id: "p".into(),
            snippet: snippet.into(),
            message: None,
        }
    }

    #[test]
    fn messages_are_matched_with_the_thread_of_their_own_machine() {
        let machines = [
            machine("desk", vec![glimpse("a", 2)]),
            machine("attic", vec![glimpse("a", 1), glimpse("b", 3)]),
        ];
        let hits = BTreeMap::from([
            (
                "attic".to_owned(),
                vec![hit("a", "the  login\nform"), hit("gone", "login")],
            ),
            ("unknown".to_owned(), vec![hit("a", "login")]),
        ]);
        let found = search("login", &machines, &hits);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].row.key(), ("attic".into(), "a".into()));
        assert_eq!(found[0].excerpt.as_deref(), Some("the login form"));
    }

    #[test]
    fn a_search_finds_machines_and_projects_without_marking_the_title() {
        let machines = [
            machine("desk", vec![glimpse("a", 2)]),
            machine("attic", vec![glimpse("b", 1)]),
        ];
        let none = BTreeMap::new();
        let found = search("attic", &machines, &none);
        assert_eq!(found[0].row.glimpse.id.as_str(), "b");
        assert!(found[0].chars.is_empty());
        assert_eq!(search("shop", &machines, &none).len(), 2);
        assert!(search("nowhere", &machines, &none).is_empty());
        let title = search("thread", &machines, &none);
        assert_eq!(title[0].chars, [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn each_state_of_a_machine_reads_differently() {
        let of = |connection, away| Standing::of(&connection, away, Some("why"));
        assert_eq!(of(Connection::Live, None), Standing::Live);
        // Connected is connected, whatever a late list says.
        assert_eq!(of(Connection::Live, Some(None)), Standing::Live);
        assert_eq!(of(Connection::Offline, Some(Some(5))), Standing::NoNetwork);
        for connection in [
            Connection::Connecting,
            Connection::Unpaired,
            Connection::Barred,
            Connection::Retrying,
            Connection::Waiting { retry_at: 1 },
            Connection::Incompatible(Side::Server),
        ] {
            assert_eq!(of(connection, Some(Some(5))), Standing::Offline(Some(5)));
        }
        assert_eq!(of(Connection::Connecting, None), Standing::Connecting);
        assert_eq!(of(Connection::Unpaired, None), Standing::Unapproved);
        assert_eq!(of(Connection::Barred, None), Standing::Barred);
        assert_eq!(
            of(Connection::Incompatible(Side::Server), None),
            Standing::Outdated(Side::Server)
        );
        assert_eq!(
            of(Connection::Retrying, None),
            Standing::Silent(Some("why".into()))
        );
    }
}
