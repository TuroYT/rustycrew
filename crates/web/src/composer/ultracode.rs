//! Ultracode: its switch beside the effort levels, the burst when it is turned on and the
//! teeth that stay on the field while it is. Styles: `styles/ultracode.css`.

use super::config::effective_model;
use crate::ui::{GEAR, Switch, moves};
use leptos::prelude::*;
use rustycrew_proto::{AgentInfo, ModelOption, RunConfig};
use std::time::Duration;

/// Teeth on the top edge of the field.
const TEETH: usize = 24;
/// The small gears that leave the big one: where to, in rem.
const CREW: [(f32, f32); 6] = [
    (-9.5, -0.5),
    (-6.5, -4.5),
    (-2.5, -6.5),
    (2.5, -6.5),
    (6.5, -4.5),
    (9.5, -0.5),
];
/// The last thing of the burst has ended.
const BURST: Duration = Duration::from_millis(1300);

/// Whether the next turn runs with it.
pub fn is_on(agent: Option<&AgentInfo>, config: &RunConfig) -> bool {
    let model = agent.and_then(|agent| effective_model(agent, config.model.as_deref()));
    let option = model.and_then(|model| {
        let mut options = model.options.iter();
        options.find(|option| option.id == ModelOption::ULTRACODE)
    });
    option.is_some_and(|option| option.value(&config.options) == ModelOption::ON)
}

/// The burst being shown: 0 for none, else a number of its own, so that one turned on again
/// starts over.
#[derive(Clone, Copy)]
pub struct Burst(RwSignal<u32>, StoredValue<u32>);

impl Burst {
    pub fn new() -> Self {
        Self(RwSignal::new(0), StoredValue::new(0))
    }

    pub fn is_shown(self) -> bool {
        self.0.get() > 0
    }

    /// Not when less movement is asked for: the teeth are there at once.
    pub fn start(self) {
        if !moves() {
            return;
        }
        let Some(mine) = self.1.try_update_value(|count| {
            *count = count.wrapping_add(1).max(1);
            *count
        }) else {
            return;
        };
        self.0.set(mine);
        set_timeout(
            move || {
                if self.0.try_get_untracked() == Some(mine) {
                    self.0.set(0);
                }
            },
            BURST,
        );
    }

    pub fn stop(self) {
        self.0.set(0);
    }
}

/// Says what it does, since it costs more.
#[component]
pub fn UltracodeRow(
    option: ModelOption,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] on_change: Callback<bool>,
) -> impl IntoView {
    view! {
        <div class="ultra-row">
            <svg class="ultra-row-gear" viewBox="-12 -12 24 24" aria-hidden="true">
                <path d=GEAR/>
            </svg>
            <Switch
                label=option.label hint=option.description.unwrap_or_default()
                checked on_change
            />
        </div>
    }
}

/// How far from the middle a tooth is, in steps: the outer ones come last.
fn from_middle(at: usize, count: usize) -> usize {
    (2 * at + 1).abs_diff(count) / 2
}

/// The mark that stays. It does not move.
#[component]
pub fn Teeth() -> impl IntoView {
    view! {
        <span class="ultra-teeth" aria-hidden="true">
            {(0..TEETH).map(|at| view! {
                <i style=format!("--step: {}", from_middle(at, TEETH))></i>
            }).collect_view()}
        </span>
    }
}

/// Once, above the field: the gear of the logo turns up and sends out its crew.
#[component]
pub fn UltracodeBurst(burst: Burst) -> impl IntoView {
    let gear = || {
        view! { <path d=GEAR/> }
    };
    // Read by number, so that another one is drawn again from its start.
    let shown = Memo::new(move |_| burst.0.get());
    view! {
        {move || (shown.get() > 0).then(|| view! {
            <div class="ultra-burst" aria-hidden="true">
                <svg class="ultra-gear" viewBox="-12 -12 24 24">{gear()}</svg>
                {CREW.map(|(x, y)| view! {
                    <svg
                        class="ultra-agent" viewBox="-12 -12 24 24"
                        style=format!("--x: {x}rem; --y: {y}rem")
                    >
                        {gear()}
                    </svg>
                }).collect_view()}
                // not translated
                <span class="ultra-word cut-lg">"Ultracode"</span>
            </div>
        })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{AgentStatus, Capabilities, Driver, ModelInfo, PermissionMode};

    #[test]
    fn it_is_on_only_where_the_model_has_it() {
        let switch = |default: &str| ModelOption {
            id: ModelOption::ULTRACODE.into(),
            label: "Ultracode".into(),
            description: None,
            choices: Vec::new(),
            default: default.into(),
        };
        let agent = |models| AgentInfo {
            id: "a".into(),
            name: "A".into(),
            driver: Driver::Claude,
            status: AgentStatus::Ready,
            version: None,
            models,
            default_model: Some("big".into()),
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        };
        let both = agent(vec![
            ModelInfo {
                options: vec![switch(ModelOption::OFF)],
                ..ModelInfo::new("big")
            },
            ModelInfo::new("small"),
        ]);
        let config = |model: Option<&str>, value: Option<&str>| RunConfig {
            agent: "a".into(),
            model: model.map(str::to_owned),
            effort: None,
            mode: PermissionMode::Supervised,
            plan: false,
            options: value
                .map(|value| (ModelOption::ULTRACODE.to_owned(), value.to_owned()))
                .into_iter()
                .collect(),
        };
        let on = Some(ModelOption::ON);
        assert!(is_on(Some(&both), &config(Some("big"), on)));
        assert!(is_on(Some(&both), &config(None, on)), "the agent's own");
        assert!(!is_on(Some(&both), &config(Some("big"), None)));
        assert!(!is_on(Some(&both), &config(Some("small"), on)));
        assert!(!is_on(Some(&both), &config(Some("typed"), on)));
        assert!(!is_on(Some(&agent(Vec::new())), &config(Some("big"), on)));
        assert!(!is_on(None, &config(Some("big"), on)));

        let mine = agent(vec![ModelInfo {
            options: vec![switch(ModelOption::ON)],
            ..ModelInfo::new("big")
        }]);
        assert!(is_on(Some(&mine), &config(None, None)), "the user's way");
        assert!(!is_on(Some(&mine), &config(None, Some(ModelOption::OFF))));
    }

    #[test]
    fn the_teeth_come_from_the_middle_out() {
        let steps: Vec<usize> = (0..6).map(|at| from_middle(at, 6)).collect();
        assert_eq!(steps, [2, 1, 0, 0, 1, 2]);
        assert_eq!(from_middle(0, 1), 0);
        assert_eq!(from_middle(0, TEETH), TEETH / 2 - 1);
    }
}
