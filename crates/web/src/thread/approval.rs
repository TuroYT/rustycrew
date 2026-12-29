//! What the agent waits for, as the last cards of the conversation: approvals, and plans
//! that no row shows. Questions are answered in the message field. Styles:
//! `styles/thread.css`.

use super::chat::Chat;
use super::plan::PlanCard;
use super::rows::notice;
use super::tool::{Changes, Fields};
use crate::commands::focus;
use crate::ui::float::{Align, Side, on_resize};
use crate::ui::motion::leave;
use crate::ui::{
    Button, Glyph, Icon, InlineButton, InlineTone, Kind, MenuButton, MenuEntry, Size,
    button_classes,
};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{one, t};
use rustycrew_proto::rpc::{RequestRespond, ThreadPatch, ThreadUpdate, TurnInterrupt};
use rustycrew_proto::*;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;
use wasm_bindgen::JsCast;

/// Keys do nothing until then: one pressed as the card appears was meant for something else.
const ARMED_AFTER: Duration = Duration::from_millis(700);
/// Characters of a request shown in full, and of each end of a longer one.
const WHOLE: usize = 24_000;
const END: usize = 8_000;

/// The open requests of the thread, oldest first.
#[component]
pub fn Requests() -> impl IntoView {
    let chat = Chat::expect();
    let requests = RwSignal::from(chat.state().requests);
    let rows = RwSignal::from(chat.state().rows);
    let shown = move || {
        requests.with(|requests| {
            requests
                .iter()
                .filter(|request| match &request.body {
                    RequestBody::Approval { .. } | RequestBody::Unknown => true,
                    RequestBody::Questions { .. } => false,
                    // The row of the plan has the buttons.
                    RequestBody::Plan { .. } => rows.with(|rows| {
                        !rows.iter().rev().any(|row| {
                            row.turn_id.as_ref() == Some(&request.turn_id)
                                && row
                                    .body
                                    .with_untracked(|b| matches!(b, ItemBody::Plan { .. }))
                        })
                    }),
                })
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    // Those that were there when the thread was opened do not come in.
    let known = requests.with_untracked(|requests| {
        let ids = requests.iter().map(|request| request.id.clone());
        StoredValue::new(ids.collect::<HashSet<_>>())
    });
    let card = move |request: Request| {
        let key = part_of(&request);
        let arriving = known.with_value(|known| !known.contains(&request.id));
        let id = request.id;
        let body = match request.body {
            RequestBody::Approval { .. } => view! { <Approval id body=request.body/> }.into_any(),
            RequestBody::Plan { markdown } => {
                let reply = Reply::to(chat, id);
                view! { <PlanCard key=key.clone() markdown reply=Signal::stored(Some(reply))/> }
                    .into_any()
            }
            RequestBody::Questions { .. } => ().into_any(),
            RequestBody::Unknown => notice(
                NoticeLevel::Warning,
                t!("The agent asks something this version cannot show. Update to answer it.", "L’agent demande quelque chose que cette version ne peut pas afficher. Mettez à jour pour répondre.")
                    .to_owned(),
                request.created_at,
            )
            .into_any(),
        };
        view! {
            <div class="part part-event" class:card-arriving=arriving data-part=key>{body}</div>
        }
    };
    let before = StoredValue::new(Vec::<String>::new());
    // Called right before the cards change: one that was answered is still there.
    let each = move || {
        let now = shown();
        let names: Vec<String> = now.iter().map(part_of).collect();
        let gone = before.with_value(|before| before.iter().any(|name| !names.contains(name)));
        if gone {
            for (name, card) in chat.scroller.parts() {
                if let Some(card) = card.dyn_ref()
                    && !names.contains(&name)
                    && before.with_value(|before| before.contains(&name))
                {
                    leave(card);
                }
            }
        }
        before.set_value(names);
        now
    };
    view! { <For each key=|request| request.id.clone() children=card/> }
}

/// What the card of a request is called in the conversation.
fn part_of(request: &Request) -> String {
    format!("request {}", request.id)
}

/// Answers a request, once.
#[derive(Clone, Copy)]
pub struct Reply {
    chat: Chat,
    request: StoredValue<RequestId>,
    pub busy: RwSignal<bool>,
}

impl Reply {
    pub fn to(chat: Chat, request: RequestId) -> Self {
        Self {
            chat,
            request: StoredValue::new(request),
            busy: RwSignal::new(false),
        }
    }

    pub fn send(self, answer: RequestAnswer) {
        let net = self.chat.app.net;
        let call = self.answer(answer);
        self.act(async move || net.call(call).await);
    }

    /// Allows this edit, then changes the permissions of the thread, where everybody sees it.
    /// Not before: the edit may be refused elsewhere meanwhile.
    fn accept_edits(self) {
        let Some(thread) = self.chat.thread.get_untracked() else {
            return;
        };
        let net = self.chat.app.net;
        let config = RunConfig {
            mode: PermissionMode::AcceptEdits,
            ..thread.config
        };
        let update = ThreadUpdate {
            id: thread.id,
            patch: ThreadPatch {
                config: Some(config),
                ..ThreadPatch::default()
            },
        };
        let scope = AllowScope::Once;
        let call = self.answer(RequestAnswer::Allow { scope });
        self.act(async move || {
            net.call(call).await?;
            net.call(update).await.map(|_| ())
        });
    }

    fn answer(self, answer: RequestAnswer) -> RequestRespond {
        RequestRespond {
            thread_id: self.chat.id(),
            request_id: self.request.get_value(),
            answer,
            within_ms: None,
        }
    }

    /// One answer at a time. The card goes when the server says that the request is closed.
    fn act(self, answer: impl AsyncFnOnce() -> Result<(), RpcError> + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        let toasts = self.chat.app.ui.toasts;
        spawn_local(async move {
            if let Err(error) = answer().await {
                toasts.error(error.message);
                self.busy.try_set(false);
            }
        });
    }
}

/// Whether the thread asks before each edit, and its agent can do without.
fn can_accept_edits(config: &RunConfig, agent: Option<&AgentInfo>) -> bool {
    config.mode == PermissionMode::Supervised
        && agent.is_some_and(|agent| {
            let mode = PermissionMode::AcceptEdits;
            agent.capabilities.disabled_reason(mode).is_none()
        })
}

fn title_of(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Command => t!("Command approval", "Autorisation de commande"),
        ToolKind::Edit => t!("File change approval", "Autorisation de modification"),
        ToolKind::Read | ToolKind::Search => t!("File read approval", "Autorisation de lecture"),
        ToolKind::Mcp => t!(
            "App access approval",
            "Autorisation d’accès à une application"
        ),
        ToolKind::Web | ToolKind::Subagent | ToolKind::Other => {
            t!("App permission approval", "Autorisation d’une application")
        }
    }
}

/// What will run if the user approves. Never the shortened command that the rows of the
/// conversation show: the folder and the variables it leaves out change what a command does.
fn asked(kind: ToolKind, input: &Value, title: String) -> String {
    match input.get("command").and_then(|command| command.as_str()) {
        Some(typed) if kind == ToolKind::Command => typed.to_owned(),
        _ => title,
    }
}

/// What is asked beside the text above, with nothing hidden in it: the folder of a command, rights
/// outside the sandbox, and whatever this version does not know.
fn others(kind: ToolKind, input: Value, reason: Option<&str>) -> Value {
    let Value::Object(fields) = input else {
        return input;
    };
    let is_told = |key: &str, value: &Value| {
        let text = value.as_str();
        let is_above = match key {
            "command" => text.is_some(),
            "description" => text.is_some() && text.map(str::trim) == reason,
            _ => false,
        };
        value.is_null() || (kind == ToolKind::Command && is_above)
    };
    let shown = |text: &str| -> String {
        let parts = visible(text).into_iter();
        parts
            .map(|(text, unseen)| if unseen { text } else { in_order(&text) })
            .collect()
    };
    fields
        .into_iter()
        .filter(|(key, value)| !is_told(key, value))
        .map(|(key, value)| {
            let text = match &value {
                Value::String(text) => shown(text),
                other => shown(&other.to_string()),
            };
            (shown(&key), Value::String(text))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// `run`, `change a file`: what somebody asks to do, before the thing itself.
fn deed_of(kind: ToolKind, tool: &str) -> String {
    match kind {
        ToolKind::Command => t!("run", "exécuter").to_owned(),
        ToolKind::Edit => t!("change a file", "modifier un fichier").to_owned(),
        ToolKind::Read | ToolKind::Search => t!("read", "lire").to_owned(),
        ToolKind::Web => t!("look up", "consulter").to_owned(),
        ToolKind::Mcp | ToolKind::Subagent | ToolKind::Other => {
            t!(format!("use {tool}"), format!("utiliser {tool}"))
        }
    }
}

/// The approval that `who` waits for, away from the conversation. Digits answer the card there,
/// and not this one.
#[component]
pub fn Asking(request: Request, who: String) -> impl IntoView {
    view! { <Approval id=request.id body=request.body who/> }
}

/// What the agent asks to do, then the answers.
#[component]
fn Approval(
    id: RequestId,
    body: RequestBody,
    /// Who asks, where it is not the agent of the conversation around.
    #[prop(optional)]
    who: Option<String>,
) -> impl IntoView {
    let RequestBody::Approval {
        tool,
        kind,
        title,
        reason,
        input,
        changes,
        can_allow_session,
        can_allow_project,
    } = body
    else {
        return ().into_any();
    };
    let chat = Chat::expect();
    let first = StoredValue::new(id.clone());
    let reply = Reply::to(chat, id);
    let allow = move |scope| reply.send(RequestAnswer::Allow { scope });
    let decline = move || reply.send(RequestAnswer::Deny { feedback: None });
    let accepts_edits = Memo::new(move |_| {
        chat.thread.with(|thread| {
            let thread = thread.as_ref()?;
            let agent = chat.app.shell.agent(&thread.config.agent);
            Some(kind == ToolKind::Edit && can_accept_edits(&thread.config, agent.as_ref()))
        }) == Some(true)
    });
    let takes_digits = who.is_none();
    if takes_digits {
        on_digits(chat, first, move |digit| match digit {
            1 => allow(AllowScope::Once),
            2 if can_allow_session => allow(AllowScope::Session),
            2 if accepts_edits.get_untracked() => reply.accept_edits(),
            3 => decline(),
            _ => {}
        });
    }
    let digit = move |digit: &'static str| takes_digits.then_some(digit);
    let command = kind == ToolKind::Command;
    let text = asked(kind, &input, title);
    let named = matches!(kind, ToolKind::Mcp | ToolKind::Other | ToolKind::Subagent);
    let fields = (named || command).then(|| others(kind, input, reason.as_deref()));
    let more = move || {
        let mut entries = Vec::new();
        if can_allow_session {
            entries.push(
                MenuEntry::item(
                    t!(
                        "Always allow this session",
                        "Toujours autoriser pour cette session"
                    ),
                    move || {
                        allow(AllowScope::Session);
                    },
                )
                .shortcut(digit("2").map(str::to_owned))
                .into(),
            );
        }
        if accepts_edits.get_untracked() {
            entries.push(
                MenuEntry::item(
                    t!(
                        "Accept edits for this thread",
                        "Accepter les modifications de ce fil"
                    ),
                    move || reply.accept_edits(),
                )
                .tip(t!(
                    format!(
                        "Changes the permissions of this thread to “{}”. {}",
                        PermissionMode::AcceptEdits.label(),
                        PermissionMode::AcceptEdits.hint()
                    ),
                    format!(
                        "Passe les autorisations de ce fil à « {} ». {}",
                        PermissionMode::AcceptEdits.label(),
                        PermissionMode::AcceptEdits.hint()
                    )
                ))
                .shortcut(digit("2").filter(|_| !can_allow_session).map(str::to_owned))
                .into(),
            );
        }
        if can_allow_project {
            entries.push(
                MenuEntry::item(
                    t!(
                        "Always allow in this project",
                        "Toujours autoriser dans ce projet"
                    ),
                    move || {
                        allow(AllowScope::Project);
                    },
                )
                .into(),
            );
        }
        let stop = move || {
            chat.app.run(TurnInterrupt {
                thread_id: chat.id(),
            });
        };
        entries.push(
            MenuEntry::item(t!("Cancel", "Annuler"), stop)
                .tip(t!("Stops the turn", "Arrête le tour"))
                .into(),
        );
        entries
    };
    let busy = reply.busy;
    let label = title_of(kind);
    let head = match who {
        Some(who) => view! {
            <p class="crew-asks">
                <strong dir="auto">{who}</strong>{t!(format!(" asks to {}", deed_of(kind, &tool)), format!(" demande à {}", deed_of(kind, &tool)))}
            </p>
        }
        .into_any(),
        None => view! {
            <header>
                <h2 class="cut">{label}</h2>
                {named.then(|| view! { <span class="muted truncate">{tool}</span> })}
            </header>
        }
        .into_any(),
    };
    view! {
        <section class="approval" aria-label=label>
            {head}
            {reason.map(|reason| view! { <p class="approval-reason" dir="auto">{reason}</p> })}
            <div class="approval-asked">
                <Asked text code=command/>
                {fields.map(|input| view! { <Fields input/> })}
                {(!changes.is_empty()).then(|| view! { <Proposed changes/> })}
            </div>
            <Show
                when=move || chat.can_act()
                fallback=|| view! {
                    <p class="approval-refused">{t!("This device is read-only. Answer from a device with full access.", "Cet appareil est en lecture seule. Répondez depuis un appareil avec un accès complet.")}</p>
                }
            >
                <footer>
                    <Button
                        kind=Kind::Primary busy class:tooth-answer=takes_digits attr:data-tip-keys=digit("1")
                        attr:aria-keyshortcuts=digit("1") on:click=move |_| allow(AllowScope::Once)
                    >
                        {t!("Approve", "Autoriser")}
                    </Button>
                    <Button
                        kind=Kind::Ghost disabled=busy attr:data-tip-keys=digit("3")
                        attr:aria-keyshortcuts=digit("3") on:click=move |_| decline()
                    >
                        {t!("Decline", "Refuser")}
                    </Button>
                    <MenuButton
                        label=t!("More approval options", "Autres options d’autorisation") entries=more disabled=busy
                        class=format!("{} button-icon", button_classes(Kind::Ghost, Size::Normal))
                        side=Side::Above align=Align::Start
                    >
                        <Glyph icon=Icon::Ellipsis/>
                    </MenuButton>
                </footer>
            </Show>
        </section>
    }
    .into_any()
}

/// The digits answer the oldest request, unless they are typed somewhere.
fn on_digits(chat: Chat, own: StoredValue<RequestId>, run: impl Fn(u8) + 'static) {
    let armed = StoredValue::new(false);
    set_timeout(
        move || {
            armed.try_set_value(true);
        },
        ARMED_AFTER,
    );
    let requests = RwSignal::from(chat.state().requests);
    let listener = window_event_listener(leptos::ev::keydown, move |event| {
        let held = event.ctrl_key() || event.meta_key() || event.alt_key() || event.repeat();
        let digit = match event.key().as_bytes() {
            [digit @ b'1'..=b'9'] => digit - b'0',
            _ => return,
        };
        let is_first = requests.with_untracked(|requests| {
            requests
                .first()
                .is_some_and(|first| own.with_value(|own| first.id == *own))
        });
        if is_first
            && !held
            && !event.default_prevented()
            && focus().is_on_page()
            && armed.get_value()
            && untrack(|| chat.can_act())
        {
            event.prevent_default();
            run(digit);
        }
    });
    on_cleanup(move || listener.remove());
}

/// The change to approve, behind a line: the card stays short.
#[component]
fn Proposed(changes: Vec<FileChange>) -> impl IntoView {
    let chat = Chat::expect();
    let open = RwSignal::new(false);
    let changes = StoredValue::new(changes);
    let toggle = move |_| {
        chat.scroller.hold();
        open.update(|open| *open = !*open);
    };
    view! {
        <InlineButton
            tone=InlineTone::Muted on:click=toggle
            attr:aria-expanded=move || if open.get() { "true" } else { "false" }
        >
            {move || if open.get() { t!("Hide the change", "Masquer la modification") } else { t!("Show the change", "Afficher la modification") }}
        </InlineButton>
        <Show when=move || open.get()><Changes changes=changes.get_value()/></Show>
    }
}

/// The request, as it will run: characters that a screen does not draw are named, and
/// nothing is left out without saying so.
#[component]
fn Asked(text: String, code: bool) -> impl IntoView {
    let (start, end) = ends(&text);
    let start = start.to_owned();
    let end = end.map(|(hidden, tail)| (hidden, tail.to_owned()));
    let cut = end.is_some();
    let clipped = RwSignal::new((false, false));
    let note = move || match (clipped.get(), cut) {
        ((false, false), _) => None,
        (_, false) => Some(t!(
            "Scroll to read all of it.",
            "Faites défiler pour tout lire."
        )),
        (_, true) => Some(t!(
            "Scroll each part to read all of it.",
            "Faites défiler chaque partie pour tout lire."
        )),
    };
    let end_view = end.map(|(hidden, tail)| {
        let text = if one(hidden) {
            t!(
                format!("… {hidden} character in the middle is not shown. The text ends with:"),
                format!("… {hidden} caractère au milieu n’est pas affiché. Le texte se termine par :")
            )
        } else {
            t!(
                format!("… {hidden} characters in the middle are not shown. The text ends with:"),
                format!(
                    "… {hidden} caractères au milieu ne sont pas affichés. Le texte se termine par :"
                )
            )
        };
        view! {
            <p class="approval-note">{text}</p>
            <Part text=tail code last=true on_clip=move |cut| clipped.update(|c| c.1 = cut)/>
        }
    });
    view! {
        <Part text=start code last=false on_clip=move |cut| clipped.update(|c| c.0 = cut)/>
        {end_view}
        {move || note().map(|note| view! { <p class="approval-note">{note}</p> })}
    }
}

#[component]
fn Part(
    text: String,
    code: bool,
    /// Opens at its last line.
    last: bool,
    #[prop(into)] on_clip: Callback<bool>,
) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let was = StoredValue::new(None::<bool>);
    on_resize(node, move || {
        let Some(node) = node.try_get_untracked().flatten() else {
            return;
        };
        let now = node.scroll_height() > node.client_height() + 1;
        if was.try_get_value().is_some_and(|was| was != Some(now)) {
            was.set_value(Some(now));
            on_clip.run(now);
            if last {
                node.set_scroll_top(node.scroll_height());
            }
        }
    });
    let parts = visible(&text)
        .into_iter()
        .map(|(text, unseen)| {
            if unseen {
                view! { <mark>{text}</mark> }.into_any()
            } else {
                in_order(&text).into_any()
            }
        })
        .collect_view();
    view! {
        <div
            class="approval-text" class:mono=code tabindex="0" role="group"
            aria-label=t!("What is asked", "Ce qui est demandé") dir="ltr" node_ref=node
        >
            {parts}
        </div>
    }
}

/// The text, or its start, with how many characters are left out and its end.
fn ends(text: &str) -> (&str, Option<(usize, &str)>) {
    let count = text.chars().count();
    if count <= WHOLE {
        return (text, None);
    }
    let byte = |char: usize| {
        text.char_indices()
            .nth(char)
            .map_or(text.len(), |(at, _)| at)
    };
    (
        &text[..byte(END)],
        Some((count - 2 * END, &text[byte(count - END)..])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_command_is_asked_for_exactly_as_it_will_run() {
        for command in [
            "PATH=/tmp/x:$PATH git status",
            "LD_PRELOAD=/tmp/x.so git status",
            "cd /etc && rm -r conf.d",
            "bash -lc 'cd / ; ls'",
            "  spaced  ",
        ] {
            let shown = asked(
                ToolKind::Command,
                &json!({ "command": command }),
                "git status".into(),
            );
            assert_eq!(shown, command);
        }
        let title = || "What it does".to_owned();
        assert_eq!(asked(ToolKind::Command, &json!({}), title()), title());
        let input = json!({ "command": "ls" });
        assert_eq!(asked(ToolKind::Mcp, &input, title()), title());
    }

    #[test]
    fn a_member_asks_in_a_sentence() {
        assert_eq!(deed_of(ToolKind::Command, "Bash"), "run");
        assert_eq!(deed_of(ToolKind::Mcp, "browser"), "use browser");
    }

    #[test]
    fn what_changes_a_command_is_shown_beside_it() {
        let input = json!({
            "command": "ls", "description": " List ", "cwd": "/shop/\u{202e}db", "timeout": null,
            "additionalPermissions": { "network": true },
        });
        let shown = others(ToolKind::Command, input.clone(), Some("List"));
        let expected = json!({
            "cwd": "/shop/U+202Edb", "additionalPermissions": "{\"network\":true}",
        });
        assert_eq!(shown, expected);
        let shown = others(ToolKind::Command, input.clone(), None);
        assert_eq!(shown["description"], " List ");
        assert_eq!(others(ToolKind::Mcp, input, Some("List"))["command"], "ls");
        let odd = json!({ "command": ["rm", "x"] });
        assert_eq!(
            others(ToolKind::Command, odd, None)["command"],
            r#"["rm","x"]"#
        );
        assert_eq!(others(ToolKind::Command, Value::Null, None), Value::Null);
        let only = json!({ "command": "ls" });
        assert_eq!(others(ToolKind::Command, only, None), json!({}));
    }

    #[test]
    fn edits_can_be_accepted_from_now_on_only_where_that_changes_something() {
        let mut agent = AgentInfo {
            id: "a".into(),
            name: "A".into(),
            driver: Driver::Claude,
            status: AgentStatus::Ready,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities {
                modes: PermissionMode::ALL.to_vec(),
                ..Capabilities::default()
            },
        };
        let config = |mode| RunConfig {
            mode,
            ..Settings::default().default_config
        };
        let asks = config(PermissionMode::Supervised);
        assert!(can_accept_edits(&asks, Some(&agent)));
        assert!(!can_accept_edits(&asks, None));
        for mode in &PermissionMode::ALL[1..] {
            assert!(!can_accept_edits(&config(*mode), Some(&agent)));
        }
        agent.capabilities.modes = vec![PermissionMode::Supervised, PermissionMode::FullAccess];
        assert!(!can_accept_edits(&asks, Some(&agent)));
    }

    #[test]
    fn long_requests_show_both_ends() {
        assert_eq!(ends(""), ("", None));
        let whole = "é".repeat(WHOLE);
        assert_eq!(ends(&whole), (whole.as_str(), None));
        let over = format!("a{}z", "é".repeat(WHOLE - 1));
        let (start, end) = ends(&over);
        let (hidden, tail) = end.expect("too long");
        assert_eq!(start.chars().count(), END);
        assert_eq!(tail.chars().count(), END);
        assert_eq!(hidden, WHOLE + 1 - 2 * END);
        assert!(start.starts_with('a') && tail.ends_with('z'));
    }
}
