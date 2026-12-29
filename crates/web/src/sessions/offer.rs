//! The past sessions of projects that were just added, offered in the sidebar once. An answer,
//! or nothing to offer, is remembered on this device.

use super::bring::{self, RECENT_MS, Wanted};
use super::pick::{Thing, count_of, is_wanted};
use crate::app::{App, use_app};
use crate::ui::{Glyph, Icon, Overlay};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{one, t};
use rustycrew_proto::rpc::SessionsList;
use rustycrew_proto::{AgentId, Millis, ProjectId, SessionFolder};
use std::collections::BTreeSet;

/// What the agents know of one project and the sidebar does not show.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    project: ProjectId,
    wanted: Vec<Wanted>,
}

/// What to offer for `projects`: their sessions that are not here, newest first.
fn offers(folders: &[SessionFolder], projects: &BTreeSet<ProjectId>) -> Vec<Offer> {
    let of = |project: &ProjectId| {
        let theirs = folders
            .iter()
            .filter(|folder| folder.project_id.as_ref() == Some(project));
        let sessions = theirs.flat_map(|folder| &folder.sessions);
        let wanted = bring::newest_first(sessions.filter(|session| is_wanted(session)), None);
        (!wanted.is_empty()).then(|| Offer {
            project: project.clone(),
            wanted,
        })
    };
    projects.iter().filter_map(of).collect()
}

/// Those a click brings in: what was said lately.
fn recent(offers: &[Offer], now: Millis) -> Vec<Wanted> {
    let all = offers.iter().flat_map(|offer| &offer.wanted);
    let mut recent: Vec<_> = all
        .filter(|wanted| now.saturating_sub(wanted.last_active) <= RECENT_MS)
        .cloned()
        .collect();
    recent.sort_by_key(|wanted| std::cmp::Reverse(wanted.last_active));
    recent
}

/// "12 past Claude sessions in ledger": who had them, when it is always the same, and where.
fn words(count: usize, agent: Option<&str>, places: &[String]) -> String {
    let place = match places {
        [only] => only.clone(),
        all => count_of(all.len(), Thing::Project),
    };
    let of = agent.map(|agent| format!("{agent} ")).unwrap_or_default();
    let with = agent.map(|agent| format!(" {agent}")).unwrap_or_default();
    if one(count) {
        t!(
            format!("{count} past {of}session in {place}"),
            format!("{count} session{with} passée dans {place}")
        )
    } else {
        t!(
            format!("{count} past {of}sessions in {place}"),
            format!("{count} sessions{with} passées dans {place}")
        )
    }
}

/// Looks for the past sessions of each project that nobody was asked about yet.
pub fn follow(app: App) {
    let asked = StoredValue::new(BTreeSet::<ProjectId>::new());
    let known = app.prefs.memo(|prefs| prefs.sessions_offered.clone());
    Effect::new(move || {
        let projects = app.shell.projects.with(|projects| {
            let ids = projects.iter().map(|project| project.id.clone());
            ids.collect::<BTreeSet<_>>()
        });
        let new: BTreeSet<ProjectId> = known.with(|known| {
            let unknown = projects.difference(known);
            asked.with_value(|asked| unknown.filter(|id| !asked.contains(id)).cloned().collect())
        });
        if new.is_empty() {
            return;
        }
        asked.update_value(|asked| asked.extend(new.iter().cloned()));
        let reply = app.net.call(SessionsList {});
        spawn_local(async move {
            // Asked again the next time the page opens.
            let Ok(list) = reply.await else { return };
            // Answered meanwhile, by the welcome for instance.
            let answered = known.get_untracked();
            let new: BTreeSet<ProjectId> = new.difference(&answered).cloned().collect();
            let found = offers(&list.folders, &new);
            let none = new
                .into_iter()
                .filter(|id| !found.iter().any(|offer| offer.project == *id));
            remember(app, none);
            app.sidebar.offers.update(|offers| offers.extend(found));
        });
    });
}

/// Does not ask about these projects again.
pub fn remember(app: App, projects: impl IntoIterator<Item = ProjectId>) {
    let projects: BTreeSet<ProjectId> = projects.into_iter().collect();
    if projects.is_empty() {
        return;
    }
    app.sidebar
        .offers
        .update(|offers| offers.retain(|offer| !projects.contains(&offer.project)));
    app.prefs
        .update(|prefs| prefs.sessions_offered.extend(projects));
}

/// A session is here now: it is no longer offered.
pub fn taken(app: App, agent: &AgentId, id: &str) {
    let is_it = |wanted: &Wanted| wanted.call.agent == *agent && wanted.call.id == id;
    let has_it = |offers: &Vec<Offer>| offers.iter().any(|o| o.wanted.iter().any(is_it));
    if app.sidebar.offers.with_untracked(has_it) {
        app.sidebar.offers.update(|offers| {
            for offer in offers.iter_mut() {
                offer.wanted.retain(|wanted| !is_it(wanted));
            }
        });
        let done = app.sidebar.offers.with_untracked(|offers| {
            let done = offers.iter().filter(|offer| offer.wanted.is_empty());
            done.map(|offer| offer.project.clone()).collect::<Vec<_>>()
        });
        remember(app, done);
    }
}

/// The offers for the projects the sidebar lists.
pub fn listed(app: App) -> Memo<Vec<Offer>> {
    Memo::new(move |_| {
        app.sidebar.filter.with(|filter| {
            app.sidebar.offers.with(|offers| {
                let shown = offers.iter().filter(|offer| {
                    // One that was removed takes its offer along.
                    app.shell.project(&offer.project).is_some()
                        && (filter.is_empty() || filter.contains(&offer.project))
                });
                shown.cloned().collect()
            })
        })
    })
}

/// The line at the top of the list, with what to do about it.
#[component]
pub fn Offers(offers: Memo<Vec<Offer>>) -> impl IntoView {
    let app = use_app();
    let text = move || {
        offers.with(|offers| {
            let wanted = || offers.iter().flat_map(|offer| &offer.wanted);
            let agents: BTreeSet<&AgentId> = wanted().map(|w| &w.call.agent).collect();
            let agent = match agents.first() {
                Some(only) if agents.len() == 1 => app.shell.agent(only).map(|agent| agent.name),
                _ => None,
            };
            let places: Vec<String> = offers
                .iter()
                .filter_map(|offer| Some(app.shell.project(&offer.project)?.name))
                .collect();
            words(wanted().count(), agent.as_deref(), &places)
        })
    };
    let answered = move || {
        let projects: Vec<ProjectId> =
            offers.with_untracked(|offers| offers.iter().map(|o| o.project.clone()).collect());
        remember(app, projects);
    };
    let has_recent = Memo::new(move |_| {
        let now = app.clock.now.get_untracked();
        offers.with(|offers| !recent(offers, now).is_empty())
    });
    let bring_in = move |_| {
        let now = app.clock.now.get_untracked();
        let wanted = offers.with_untracked(|offers| recent(offers, now));
        answered();
        bring::bring_in(app, wanted);
    };
    let choose = move |_| {
        let only = offers.with_untracked(|offers| match offers.as_slice() {
            [one] => Some(one.project.clone()),
            _ => None,
        });
        app.ui.show(Overlay::PastSessions(only));
    };
    view! {
        <Show when=move || offers.with(|offers| !offers.is_empty())>
            <div class="sidebar-offer" role="status">
                <Glyph icon=Icon::History/>
                <p dir="auto">{text}</p>
                <button
                    type="button" class="corner-button" aria-label=t!("Not now", "Plus tard") data-tip=t!("Not now", "Plus tard")
                    on:click=move |_| answered()
                >
                    <Glyph icon=Icon::X/>
                </button>
                <div class="sidebar-offer-actions">
                    <Show when=move || has_recent.get()>
                        <button
                            type="button" class="empty-button" on:click=bring_in
                            data-tip=t!("Those of the last 30 days", "Celles des 30 derniers jours")
                        >
                            {t!("Bring in", "Reprendre")}
                        </button>
                    </Show>
                    <button type="button" class="empty-button" on:click=choose>{t!("Choose…", "Choisir…")}</button>
                </div>
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::super::pick::tests::{folder, session};
    use super::*;

    fn at(id: &str, last_active: Millis) -> rustycrew_proto::PastSession {
        let mut session = session(id, id);
        session.last_active = last_active;
        session
    }

    #[test]
    fn only_what_is_not_here_is_offered_for_the_projects_that_were_asked() {
        let mut here = at("here", 9);
        here.thread_id = Some("t".into());
        let folders = [
            folder(
                "/a",
                Some("a"),
                vec![at("old", 1), here.clone(), at("new", 5)],
            ),
            folder("/b", Some("b"), vec![here]),
            folder("/c", Some("c"), vec![at("not-asked", 1)]),
            folder("", None, vec![at("nowhere", 1)]),
        ];
        let found = offers(&folders, &["a", "b"].map(ProjectId::from).into());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].project, "a".into());
        let ids: Vec<_> = found[0].wanted.iter().map(|w| w.call.id.as_str()).collect();
        assert_eq!(ids, ["new", "old"]);
        assert!(offers(&folders, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn a_click_brings_in_the_last_month_of_every_project() {
        const NOW: Millis = RECENT_MS * 2;
        let folders = [
            folder(
                "/a",
                Some("a"),
                vec![at("edge", NOW - RECENT_MS), at("old", NOW - RECENT_MS - 1)],
            ),
            folder("/b", Some("b"), vec![at("new", NOW)]),
        ];
        let found = offers(&folders, &["a", "b"].map(ProjectId::from).into());
        let ids: Vec<_> = recent(&found, NOW).into_iter().map(|w| w.call.id).collect();
        assert_eq!(ids, ["new", "edge"]);
        assert!(recent(&[], NOW).is_empty());
    }

    #[test]
    fn the_line_says_how_many_whose_and_where() {
        let places = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            words(12, Some("Claude"), &places(&["ledger"])),
            "12 past Claude sessions in ledger"
        );
        assert_eq!(
            words(1, None, &places(&["a", "b"])),
            "1 past session in 2 projects"
        );
    }
}
