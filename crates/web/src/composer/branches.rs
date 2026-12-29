//! The list of branches, searched on the server and read page by page. Styles:
//! `styles/composer.css`.

use crate::app::use_app;
use crate::ui::{
    Align, Badge, BadgeKind, Glyph, Icon, Popover, PrMark, Side, Spinner, Switch, copy, scroll_to,
};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::GitBranches;
use rustycrew_proto::{Branch, ProjectId};

const PAGE: u32 = 50;
/// So that fast typing makes one call.
const PAUSE_MS: u32 = 120;
/// The next page is asked for this close to the end of the list, in pixels.
const NEAR_END: i32 = 80;

/// The branches found so far for what is typed.
#[derive(Clone, Copy)]
struct Search {
    project: ProjectSignal,
    query: RwSignal<String>,
    found: RwSignal<Vec<Branch>>,
    cursor: RwSignal<Option<String>>,
    loading: RwSignal<bool>,
    failed: RwSignal<Option<String>>,
    /// Number of the last call. An older answer is dropped.
    latest: StoredValue<u64>,
}

type ProjectSignal = Signal<Option<ProjectId>>;

impl Search {
    fn new(project: ProjectSignal) -> Self {
        let this = Self {
            project,
            query: RwSignal::new(String::new()),
            found: RwSignal::new(Vec::new()),
            cursor: RwSignal::new(None),
            loading: RwSignal::new(true),
            failed: RwSignal::new(None),
            latest: StoredValue::new(0),
        };
        let app = use_app();
        Effect::new(move |before: Option<()>| {
            this.query.track();
            this.project.track();
            this.ask(app, None, before.is_some());
        });
        this
    }

    fn ask(&self, app: crate::app::App, cursor: Option<String>, paused: bool) {
        let this = *self;
        let Some(project_id) = this.project.get_untracked() else {
            this.loading.set(false);
            return;
        };
        this.latest.update_value(|latest| *latest += 1);
        let mine = this.latest.get_value();
        this.loading.set(true);
        let call = GitBranches {
            project_id,
            query: this.query.with_untracked(|query| query.trim().to_owned()),
            cursor: cursor.clone(),
            limit: PAGE,
        };
        spawn_local(async move {
            if paused {
                gloo_timers::future::TimeoutFuture::new(PAUSE_MS).await;
            }
            if this.latest.try_get_value() != Some(mine) {
                return;
            }
            let answer = app.net.call(call).await;
            if this.latest.try_get_value() != Some(mine) {
                return;
            }
            match answer {
                Ok(page) => {
                    let _ = this.found.try_update(|found| {
                        if cursor.is_none() {
                            found.clear();
                        }
                        found.extend(page.branches);
                    });
                    let _ = this.cursor.try_set(page.next_cursor);
                    let _ = this.failed.try_set(None);
                }
                Err(error) => {
                    let _ = this.failed.try_set(Some(error.message));
                }
            }
            let _ = this.loading.try_set(false);
        });
    }

    fn more(&self, app: crate::app::App) {
        if !self.loading.get_untracked()
            && let Some(cursor) = self.cursor.get_untracked()
        {
            self.ask(app, Some(cursor), false);
        }
    }
}

/// Whether a branch can be made with this name, close enough to what git allows to not
/// offer what it will refuse.
fn can_create(name: &str, found: &[Branch]) -> bool {
    let bad_sign = |c: char| {
        c.is_whitespace() || c.is_control() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    let bad_part = |part: &str| {
        part.is_empty() || part.starts_with('.') || part.ends_with(".lock") || part.ends_with('.')
    };
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains(bad_sign)
        && !name.contains("..")
        && !name.contains("@{")
        && name != "@"
        && !name.split('/').any(bad_part)
        && found.iter().all(|branch| branch.name != name)
}

/// The switch at the foot of the list of a new thread.
#[derive(Clone, Copy)]
pub struct FromRemote {
    pub on: Signal<bool>,
    pub change: Callback<bool>,
}

/// A button with the branch in use, that opens the list.
#[component]
pub fn BranchButton(
    project: ProjectSignal,
    /// The branch in use. `None` when nothing is known of it.
    current: Signal<Option<String>>,
    /// Said under the list, when choosing does more than one could think.
    #[prop(optional, into)]
    note: Signal<Option<String>>,
    on_pick: Callback<Branch>,
    /// Makes a branch. Without it the list only offers those there are.
    #[prop(optional_no_strip)]
    on_create: Option<Callback<String>>,
    #[prop(optional_no_strip)] from_remote: Option<FromRemote>,
    #[prop(into)] disabled: Signal<bool>,
    /// Looks like a row of the details card, and opens under it.
    #[prop(optional)]
    row: bool,
) -> impl IntoView {
    let app = use_app();
    let (class, side) = if row {
        ("details-row", Side::Below)
    } else {
        ("control control-xs", Side::Above)
    };
    let opener = RwSignal::new(false);
    app.commands.on("composer.branch", move || opener.set(true));
    let label = move || {
        current
            .get()
            .unwrap_or_else(|| t!("Select ref", "Choisir une réf.").to_owned())
    };
    let tip = Signal::derive(move || {
        let keys = app.commands.shortcut("composer.branch");
        keys.map_or_else(label, |keys| format!("{} · {keys}", label()))
    });
    view! {
        <Popover
            label=Signal::derive(move || match current.get() {
                Some(name) => t!(format!("Branch: {name}"), format!("Branche : {name}")),
                None => t!("Select ref", "Choisir une réf.").to_owned(),
            })
            class side align=Align::End
            panel="branches" opener tip disabled
            content=move |close| view! {
                <Panel project current note on_pick on_create from_remote close/>
            }.into_any()
        >
            <Glyph icon=Icon::GitBranch/>
            <span class=if row { "truncate" } else { "control-label" }>{label}</span>
            {row.then(|| view! { <span class="details-open"><Glyph icon=Icon::ChevronDown/></span> })}
        </Popover>
    }
}

#[component]
fn Panel(
    project: ProjectSignal,
    current: Signal<Option<String>>,
    note: Signal<Option<String>>,
    on_pick: Callback<Branch>,
    on_create: Option<Callback<String>>,
    from_remote: Option<FromRemote>,
    close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let search = Search::new(project);
    let at = RwSignal::new(0usize);
    let list = NodeRef::<html::Div>::new();
    let id = crate::ui::unique();
    let new_name = Memo::new(move |_| {
        let name = search.query.with(|query| query.trim().to_owned());
        let settled = !search.loading.get() && search.failed.with(Option::is_none);
        let known = search.found.with(|found| !can_create(&name, found));
        (on_create.is_some() && settled && !known).then_some(name)
    });
    let count = move || {
        search.found.with_untracked(Vec::len) + usize::from(new_name.get_untracked().is_some())
    };
    Effect::new(move |_| {
        search.query.track();
        at.set(0);
    });
    Effect::new(move |_| {
        let line = document().get_element_by_id(&format!("branch-{id}-{}", at.get()));
        if let Some(line) = line {
            scroll_to(&line);
        }
    });
    let choose = move |line: usize| {
        let found = search
            .found
            .with_untracked(|found| found.get(line).cloned());
        match (found, new_name.get_untracked(), on_create) {
            (Some(branch), ..) => on_pick.run(branch),
            (None, Some(name), Some(create)) => create.run(name),
            _ => return,
        }
        close.run(());
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        let last = count().saturating_sub(1);
        match event.key().as_str() {
            "ArrowDown" => at.update(|at| *at = (*at + 1).min(last)),
            "ArrowUp" => at.update(|at| *at = at.saturating_sub(1)),
            "Enter" if !event.is_composing() => choose(at.get_untracked()),
            _ => return,
        }
        event.prevent_default();
    };
    let on_scroll = move |_| {
        if let Some(list) = list.get_untracked()
            && list.scroll_height() - list.scroll_top() - list.client_height() < NEAR_END
        {
            search.more(app);
        }
    };
    let row = move |line: usize, class: &'static str| {
        (
            format!("branch-{id}-{line}"),
            class,
            Memo::new(move |_| at.get() == line),
        )
    };
    let lines = move || {
        let now = current.get();
        let rows = search.found.get().into_iter().enumerate();
        rows.map(|(line, branch)| {
            let (id, class, is_at) = row(line, "branch-row");
            let is_current = now.as_deref() == Some(branch.name.as_str());
            let name = branch.name.clone();
            let badge = if is_current {
                Some(t!("current", "actuelle"))
            } else if branch.checked_out_at.is_some() {
                Some("worktree")
            } else if branch.default {
                Some(t!("default", "par défaut"))
            } else {
                branch.remote.then_some(t!("remote", "distante"))
            };
            view! {
                <div
                    class=class id=id role="option" class:current=is_at
                    aria-selected=if is_current { "true" } else { "false" }
                    data-tip=branch.checked_out_at.clone().map(|path| t!(format!("Checked out in {path}"), format!("Extraite dans {path}")))
                    on:mousedown=|event| event.prevent_default()
                    on:pointermove=move |_| if at.get_untracked() != line { at.set(line) }
                    on:click=move |_| choose(line)
                    on:contextmenu=move |event| {
                        event.prevent_default();
                        copy(app, name.clone(), t!("Branch name", "Nom de branche"));
                    }
                >
                    <Glyph icon=if is_current { Icon::Check } else { Icon::GitBranch }/>
                    <span class="branch-name" dir="ltr">{branch.name.clone()}</span>
                    {branch.pr.map(|pr| view! {
                        <span class="branch-pr"><PrMark state=Signal::stored(pr.state)/>{format!("#{}", pr.number)}</span>
                    })}
                    {badge.map(|badge| view! { <Badge kind=BadgeKind::Secondary small=true>{badge}</Badge> })}
                </div>
            }
        })
        .collect_view()
    };
    let nothing = move || {
        if let Some(why) = search.failed.get() {
            return Some(t!(
                format!("The branches could not be read: {why}"),
                format!("Impossible de lire les branches : {why}")
            ));
        }
        let empty = search.found.with(Vec::is_empty) && new_name.with(Option::is_none);
        empty.then(|| {
            if search.loading.get() {
                t!("Loading refs...", "Chargement des références…").to_owned()
            } else {
                t!("No refs found.", "Aucune référence trouvée.").to_owned()
            }
        })
    };
    view! {
        <label class="picker-search">
            <Glyph icon=Icon::Search/>
            <input
                type="text" autofocus placeholder={t!("Search refs...", "Rechercher une référence…")} aria-label={t!("Search refs", "Rechercher une référence")} dir="ltr"
                role="combobox" aria-expanded="true" aria-controls=format!("branches-{id}")
                aria-activedescendant=move || format!("branch-{id}-{}", at.get())
                autocomplete="off" spellcheck="false"
                prop:value=search.query
                on:input=move |event| search.query.set(event_target_value(&event))
                on:keydown=on_key
            />
        </label>
        <div
            class="branch-list" role="listbox" aria-label={t!("Refs", "Références")} id=format!("branches-{id}")
            node_ref=list on:scroll=on_scroll
        >
            {lines}
            {move || new_name.get().map(|name| {
                let line = search.found.with(Vec::len);
                let (id, class, is_at) = row(line, "branch-row");
                view! {
                    <div
                        class=class id=id role="option" class:current=is_at aria-selected="false"
                        on:mousedown=|event| event.prevent_default()
                        on:pointermove=move |_| if at.get_untracked() != line { at.set(line) }
                        on:click=move |_| choose(line)
                    >
                        <Glyph icon=Icon::GitBranchPlus/>
                        <span class="branch-name">{t!("Create ", "Créer ")}<strong dir="ltr">{name}</strong></span>
                    </div>
                }
            })}
            {move || nothing().map(|words| view! { <p class="picker-empty" role="status">{words}</p> })}
            <Show when=move || search.loading.get() && !search.found.with(Vec::is_empty)>
                <p class="branch-more" role="status"><Spinner/>{t!("Loading more refs...", "Chargement d’autres références…")}</p>
            </Show>
        </div>
        {move || note.get().map(|note| view! { <p class="branch-note">{note}</p> })}
        {from_remote.map(|from| view! {
            <div class="branch-foot" data-tip={t!("Uses the latest commit of the branch on its remote, instead of the one on this machine.", "Utilise le dernier commit de la branche sur le dépôt distant, plutôt que celui de cette machine.")}>
                <Glyph icon=Icon::RefreshCw/>
                <Switch label={t!("Start from remote", "Partir du distant")} checked=from.on on_change=move |on: bool| from.change.run(on)/>
            </div>
        })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, remote: bool) -> Branch {
        Branch {
            name: name.into(),
            remote,
            current: false,
            checked_out_at: None,
            committed_at: 0,
            default: false,
            pr: None,
        }
    }

    #[test]
    fn only_names_git_takes_are_offered() {
        for name in ["feat/écran", "fix-1", "a.b", "v1.0"] {
            assert!(can_create(name, &[]), "{name}");
        }
        for name in [
            "", "-x", "a b", "a..b", "a//b", "/a", "a/", ".a", "a/.b", "a.lock", "a.", "a~1", "@",
            "a@{1}", "a:b", "a\\b", "a\tb",
        ] {
            assert!(!can_create(name, &[]), "{name:?}");
        }
        assert!(!can_create("main", &[branch("main", false)]));
        assert!(can_create("Main", &[branch("main", false)]));
    }
}
