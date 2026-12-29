//! A plan of the agent: its text, what can be done with it, and the approval while it waits
//! for one. Styles: `styles/thread.css`.

use super::approval::Reply;
use super::chat::Chat;
use super::copy::download;
use super::markdown::Markdown;
use crate::ui::float::Align;
use crate::ui::{
    Button, Dialog, Glyph, Icon, Kind, MenuButton, MenuEntry, Select, SelectOption, Size,
    TextField, button_classes, copy,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::FileWrite;
use rustycrew_proto::*;

/// A plan longer than this is folded to its first lines.
const LONG: (usize, usize) = (900, 20);
const PREVIEW_LINES: usize = 10;

/// The title of a plan, and the plan without it.
fn split(markdown: &str) -> (Option<&str>, &str) {
    let text = markdown.trim_start_matches(['\n', '\r']);
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    if let Some(title) = heading(first) {
        return (Some(title), rest.trim_start_matches(['\n', '\r']));
    }
    (text.lines().find_map(heading), text)
}

fn heading(line: &str) -> Option<&str> {
    let hashes = line.trim_start();
    let text = hashes.trim_start_matches('#');
    let level = hashes.len() - text.len();
    let title = text.trim().trim_end_matches('#').trim_end();
    let is_heading = (1..=6).contains(&level) && text.starts_with([' ', '\t']);
    (is_heading && !title.is_empty()).then_some(title)
}

fn is_long(markdown: &str) -> bool {
    markdown.chars().count() > LONG.0 || markdown.lines().count() > LONG.1
}

fn preview(markdown: &str) -> String {
    let mut lines = markdown.trim_end().lines();
    let mut shown: Vec<&str> = lines.by_ref().take(PREVIEW_LINES).collect();
    if lines.next().is_some() {
        shown.push("\n…");
    }
    shown.join("\n")
}

/// `Offline map: caching` becomes `offline-map-caching.md`.
fn file_name(title: Option<&str>) -> String {
    let mut name = String::new();
    for char in title.unwrap_or("plan").chars() {
        if char.is_alphanumeric() {
            name.extend(char.to_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.trim_end_matches('-').chars().take(80).collect();
    let name = if name.is_empty() { "plan" } else { &name };
    format!("{name}.md")
}

#[component]
pub fn PlanCard(
    /// Names the card for its folds.
    key: String,
    markdown: String,
    /// The request to answer, while there is one.
    #[prop(into)]
    reply: Signal<Option<Reply>>,
) -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let (title, body) = split(&markdown);
    let title = title.map(str::to_owned);
    let name = StoredValue::new(file_name(title.as_deref()));
    let long = is_long(body);
    let (short, body) = (preview(body), body.to_owned());
    let fold = chat.fold(&format!("plan {key}"), !long);
    let shown = Memo::new(move |_| {
        if fold.open.get() {
            body.clone()
        } else {
            short.clone()
        }
    });
    let whole = StoredValue::new(markdown);
    let asked = move || reply.with(Option::is_some);
    let saving = RwSignal::new(false);
    let actions = move || {
        let mut actions = vec![
            MenuEntry::item(
                t!("Copy to clipboard", "Copier dans le presse-papiers"),
                move || copy(app, whole.get_value(), t!("Plan", "Plan")),
            )
            .icon(Icon::Copy)
            .into(),
            MenuEntry::item(
                t!("Download as markdown", "Télécharger en Markdown"),
                move || {
                    if !whole.with_value(|text| name.with_value(|name| download(name, text))) {
                        app.ui.toasts.error(t!(
                            "The browser refused the download.",
                            "Le navigateur a refusé le téléchargement."
                        ));
                    }
                },
            )
            .icon(Icon::Download)
            .into(),
        ];
        if untrack(|| chat.can_act()) {
            let save = MenuEntry::item(
                t!("Save to workspace", "Enregistrer dans le projet"),
                move || saving.set(true),
            );
            actions.push(save.icon(Icon::Save).into());
        }
        actions
    };
    view! {
        <section class="plan" aria-label=t!("Proposed plan", "Plan proposé")>
            <header>
                <span class="plan-word" class:cut=asked>{t!("Plan", "Plan")}</span>
                <h2 dir="auto">{title.unwrap_or_else(|| t!("Proposed plan", "Plan proposé").to_owned())}</h2>
                <MenuButton
                    label=t!("Plan actions", "Actions du plan") entries=actions align=Align::End
                    class=format!("{} button-icon", button_classes(Kind::GhostMuted, Size::Sm))
                >
                    <Glyph icon=Icon::Ellipsis/>
                </MenuButton>
            </header>
            <div class="plan-body" class:folded=move || !fold.open.get()>
                <Markdown text=shown streaming=false/>
            </div>
            {long.then(|| view! {
                <div class="plan-more">
                    <Button
                        kind=Kind::Outline size=Size::Sm attr:aria-expanded=move || fold.expanded()
                        on:click=move |_| fold.toggle()
                    >
                        {move || if fold.open.get() { t!("Collapse plan", "Réduire le plan") } else { t!("Expand plan", "Développer le plan") }}
                    </Button>
                </div>
            })}
            {move || reply.get().filter(|_| chat.can_act()).map(|reply| view! { <Decide reply/> })}
            <Show when=move || saving.get()>
                <Save
                    name=name.get_value() text=whole.get_value()
                    on_close=move |()| saving.set(false)
                />
            </Show>
        </section>
    }
}

/// Leaving plan mode: with which permissions, or not yet.
#[component]
fn Decide(reply: Reply) -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let mode = RwSignal::new(chat.thread.with_untracked(|thread| {
        thread
            .as_ref()
            .map(|thread| thread.config.mode)
            .unwrap_or_default()
    }));
    let options = Memo::new(move |_| {
        let known = chat
            .thread
            .get()
            .and_then(|thread| app.shell.agent(&thread.config.agent))
            .map(|agent| agent.capabilities.modes)
            .filter(|modes| !modes.is_empty());
        known
            .unwrap_or_else(|| PermissionMode::ALL.to_vec())
            .into_iter()
            .map(|mode| SelectOption {
                hint: mode.hint().to_owned(),
                ..SelectOption::new(mode.label(), mode.label())
            })
            .collect::<Vec<_>>()
    });
    let choose = move |label: String| {
        if let Some(found) = PermissionMode::ALL
            .into_iter()
            .find(|mode| mode.label() == label)
        {
            mode.set(found);
        }
    };
    let busy = reply.busy;
    view! {
        <footer>
            <Button
                kind=Kind::Primary busy
                on:click=move |_| reply.send(RequestAnswer::ApprovePlan { mode: mode.get_untracked() })
            >
                {t!("Start working", "Commencer")}
            </Button>
            <Button
                kind=Kind::Ghost disabled=busy
                attr:data-tip=t!("Write what should change in the message field", "Décrivez les changements dans le champ de message")
                on:click=move |_| { app.commands.run("composer.focus"); }
            >
                {t!("Ask for changes", "Demander des changements")}
            </Button>
            <Select
                label=t!("Permissions while it works", "Autorisations pendant le travail") options on_change=choose
                value=Signal::derive(move || mode.get().label().to_owned())
                icon=Icon::Shield quiet=true disabled=busy
            />
        </footer>
    }
}

#[component]
fn Save(name: String, text: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let path = RwSignal::new(name);
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let text = StoredValue::new(text);
    let root = chat
        .thread
        .with_untracked(|thread| thread.as_ref().map(|t| t.workspace.path.clone()))
        .unwrap_or_default();
    let blank = Memo::new(move |_| path.with(|path| path.trim().is_empty()));
    let save = move || {
        if blank.get_untracked() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let reply = app.net.call(FileWrite {
            thread_id: chat.id(),
            path: path.with_untracked(|path| path.trim().to_owned()),
            text: text.get_value(),
            version: None,
        });
        spawn_local(async move {
            match reply.await {
                Ok(_) => {
                    app.ui.toasts.success(t!(
                        "Plan saved to workspace",
                        "Plan enregistré dans le projet"
                    ));
                    on_close.try_run(());
                }
                Err(refused) => {
                    error.try_set(Some(t!(
                        format!("Could not save plan. {}", refused.message),
                        format!("Impossible d’enregistrer le plan. {}", refused.message)
                    )));
                }
            }
            busy.try_set(false);
        });
    };
    let footer = move || {
        view! {
            <Button kind=Kind::Outline on:click=move |_| on_close.run(())>{t!("Cancel", "Annuler")}</Button>
            <Button kind=Kind::Primary busy disabled=blank on:click=move |_| save()>
                {move || if busy.get() { t!("Saving...", "Enregistrement...") } else { t!("Save", "Enregistrer") }}
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog
            title=t!("Save plan to workspace", "Enregistrer le plan dans le projet") on_close footer=Box::new(footer)
            description=t!(format!("Enter a path relative to {root}."), format!("Saisissez un chemin relatif à {root}."))
        >
            <form on:submit=move |event| {
                event.prevent_default();
                save();
            }>
                <TextField label=t!("Workspace path", "Chemin dans le projet") value=path error mono=true autofocus=true/>
            </form>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_heading_names_the_plan() {
        assert_eq!(split(""), (None, ""));
        assert_eq!(split("# Map é\n\n- a"), (Some("Map é"), "- a"));
        assert_eq!(split("\n## A ##"), (Some("A"), ""));
        // A later one names it too, and stays in the text.
        assert_eq!(split("Before\n# A\nb"), (Some("A"), "Before\n# A\nb"));
        for text in ["#a", "#######  a", "# ", "a # b"] {
            assert_eq!(split(text), (None, text), "{text}");
        }
    }

    #[test]
    fn long_plans_are_folded() {
        assert!(!is_long(&"é".repeat(900)));
        assert!(is_long(&"é".repeat(901)));
        assert!(!is_long(&["a"; 20].join("\n")));
        assert!(is_long(&["a"; 21].join("\n")));
        assert_eq!(preview("a\nb\n"), "a\nb");
        assert_eq!(preview(&["a"; 10].join("\n")).lines().count(), 10);
        assert!(preview(&["a"; 11].join("\n")).ends_with("\n…"));
    }

    #[test]
    fn plans_have_a_file_name() {
        assert_eq!(
            file_name(Some("Offline map: caching!")),
            "offline-map-caching.md"
        );
        assert_eq!(file_name(Some("Éte 1")), "éte-1.md");
        assert_eq!(file_name(Some("../..")), "plan.md");
        assert_eq!(file_name(None), "plan.md");
        assert_eq!(file_name(Some(&"é".repeat(90))).chars().count(), 83);
    }
}
