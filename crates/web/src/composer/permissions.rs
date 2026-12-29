//! What the agent may do without asking. Styles: `styles/composer.css`.

use super::config::effective_mode;
use super::focus_first;
use crate::app::use_app;
use crate::ui::float::{Align, Side};
use crate::ui::{Glyph, Icon, Popover};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{AgentInfo, PermissionMode, RunConfig};

pub fn icon_of(mode: PermissionMode) -> Icon {
    match mode {
        PermissionMode::Supervised => Icon::Lock,
        PermissionMode::AcceptEdits => Icon::PenLine,
        PermissionMode::Auto => Icon::ShieldCheck,
        PermissionMode::FullAccess => Icon::ShieldOff,
        PermissionMode::Unknown => Icon::CircleHelp,
    }
}

/// The mode `by` places away among those the agent has, without going round.
fn neighbour(agent: &AgentInfo, now: PermissionMode, by: isize) -> Option<PermissionMode> {
    let modes: Vec<_> = PermissionMode::ALL
        .into_iter()
        .filter(|mode| agent.capabilities.disabled_reason(*mode).is_none())
        .collect();
    let at = modes.iter().position(|mode| *mode == now)?;
    modes.get(at.checked_add_signed(by)?).copied()
}

/// The mode the next turn runs in, whatever was chosen for another agent. One that only the
/// server knows is said to be unknown: naming a safer one would be a lie.
pub fn mode_of(agent: Memo<Option<AgentInfo>>, config: Signal<RunConfig>) -> Memo<PermissionMode> {
    Memo::new(move |_| {
        let config = config.get();
        if config.mode == PermissionMode::Unknown {
            return config.mode;
        }
        agent.with(|agent| {
            agent
                .as_ref()
                .map_or(config.mode, |agent| effective_mode(&config, agent))
        })
    })
}

/// The modes side by side, with what the one under the pointer means.
#[component]
pub fn PermissionsSection(
    agent: Memo<Option<AgentInfo>>,
    config: Signal<RunConfig>,
    on_change: Callback<RunConfig>,
) -> impl IntoView {
    let mode = mode_of(agent, config);
    let preview = RwSignal::new(None::<PermissionMode>);
    let shown = move || preview.get().unwrap_or_else(|| mode.get());
    let reason = move |mode: PermissionMode| {
        agent.with(|agent| {
            let agent = agent.as_ref()?;
            agent.capabilities.disabled_reason(mode).map(str::to_owned)
        })
    };
    let choose = move |next: PermissionMode| {
        if untrack(|| reason(next)).is_none() {
            on_change.run(RunConfig {
                mode: next,
                ..config.get_untracked()
            });
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        let by = match event.key().as_str() {
            "ArrowRight" | "ArrowDown" => 1,
            "ArrowLeft" | "ArrowUp" => -1,
            _ => return,
        };
        event.prevent_default();
        let now = mode.get_untracked();
        let next = agent.with_untracked(|agent| neighbour(agent.as_ref()?, now, by));
        if let Some(next) = next {
            preview.set(None);
            choose(next);
            // The segment that was just chosen is the one to go on from.
            request_animation_frame(|| focus_first(".permissions [aria-checked=true]"));
        }
    };
    view! {
        <div class="permissions">
            <h3>{t!("Permissions", "Autorisations")}</h3>
            <div class="permission-modes" role="radiogroup" aria-label={t!("Permissions", "Autorisations")} on:keydown=on_key>
                {PermissionMode::ALL.map(|option| {
                    let is_on = Memo::new(move |_| mode.get() == option);
                    // Tab must reach one of them, also when none is chosen.
                    let is_reached = move || {
                        let entry = mode.get() == PermissionMode::Unknown
                            && option == PermissionMode::ALL[0];
                        is_on.get() || entry
                    };
                    let is_first = untrack(is_reached);
                    view! {
                        <button
                            type="button" role="radio" aria-label=option.label()
                            aria-checked=move || if is_on.get() { "true" } else { "false" }
                            aria-disabled=move || reason(option).map(|_| "true")
                            tabindex=move || if is_reached() { "0" } else { "-1" }
                            autofocus=is_first
                            on:click=move |_| choose(option)
                            on:pointerenter=move |_| preview.set(Some(option))
                            on:pointerleave=move |_| preview.set(None)
                        >
                            <Glyph icon=icon_of(option)/>
                        </button>
                    }
                }).collect_view()}
            </div>
            <p class="permission-about" aria-live="polite">
                <strong>{move || shown().label()}</strong>
                <span>{move || reason(shown()).unwrap_or_else(|| shown().hint().to_owned())}</span>
            </p>
        </div>
    }
}

/// The mode in force, as a button that opens the choice.
#[component]
pub fn PermissionsButton(
    agent: Memo<Option<AgentInfo>>,
    #[prop(into)] config: Signal<RunConfig>,
    on_change: Callback<RunConfig>,
    /// Classes of the button.
    class: &'static str,
    #[prop(optional)] opener: Option<RwSignal<bool>>,
    /// Points up, for a button at the bottom of a panel.
    #[prop(optional)]
    chevron: bool,
) -> impl IntoView {
    let app = use_app();
    let mode = mode_of(agent, config);
    let opener = opener.unwrap_or_else(|| RwSignal::new(false));
    let tip = Signal::derive(move || {
        let keys = app.commands.shortcut("composer.permissions");
        keys.map_or_else(
            || t!("Permissions", "Autorisations").to_owned(),
            |keys| {
                t!(
                    format!("Permissions · {keys}"),
                    format!("Autorisations · {keys}")
                )
            },
        )
    });
    view! {
        <Popover
            label=Signal::derive(move || t!(format!("Permissions: {}", mode.get().label()), format!("Autorisations : {}", mode.get().label())))
            class side=Side::Above align=Align::End panel="permissions-panel" opener tip
            disabled=Signal::derive(move || !app.shell.full_access())
            content=move |_| view! { <PermissionsSection agent config on_change/> }.into_any()
        >
            <Glyph icon=Signal::derive(move || icon_of(mode.get()))/>
            <span class="control-label">{move || mode.get().label()}</span>
            {chevron.then(|| view! { <Glyph icon=Icon::ChevronUp/> })}
        </Popover>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{AgentStatus, Capabilities, Driver};

    #[test]
    fn arrows_skip_the_modes_an_agent_lacks_and_stop_at_the_ends() {
        let agent = AgentInfo {
            id: "a".into(),
            name: "A".into(),
            driver: Driver::Codex,
            status: AgentStatus::Ready,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities {
                modes: vec![PermissionMode::Supervised, PermissionMode::FullAccess],
                ..Capabilities::default()
            },
        };
        let next = |from, by| neighbour(&agent, from, by);
        assert_eq!(
            next(PermissionMode::Supervised, 1),
            Some(PermissionMode::FullAccess)
        );
        assert_eq!(next(PermissionMode::Supervised, -1), None);
        assert_eq!(next(PermissionMode::FullAccess, 1), None);
        assert_eq!(next(PermissionMode::Auto, 1), None);
    }
}
