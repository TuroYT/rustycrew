//! Settings: how threads start, and when they are settled.

use super::config::ConfigPicker;
use super::controls::{Block, ChoiceRow, NumberRow, Row, Server, SwitchRow, locked};
use super::index;
use super::save::{Status, use_saver};
use crate::app::use_app;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{RunConfig, Settings, WorkspaceKind};

/// Beyond ten years the number is a typo.
const MAX_SETTLE_DAYS: u32 = 3650;

/// Defaults of new threads, and settling.
#[component]
pub fn Threads() -> impl IntoView {
    view! {
        <NewThreads/>
        <Block title={t!("Snooze", "Pause")}>
            <super::snooze_options::SnoozeOptions/>
        </Block>
        <Block title={t!("Restarts", "Redémarrages")}>
            <SwitchRow
                entry=&index::RESUME_AFTER_RESTART
                binding=Server::new(|s| s.resume_after_restart, |s, v| s.resume_after_restart = v)
            />
        </Block>
        <Block title={t!("Usage limits", "Limites d’utilisation")}>
            <SwitchRow
                entry=&index::AUTO_RESUME
                binding=Server::new(|s| s.auto_resume, |s, v| s.auto_resume = v)
            />
        </Block>
        <Block title={t!("Settling", "Classement")}>
            <NumberRow
                entry=&index::AUTO_SETTLE unit={t!("days", "jours")}
                binding=Server::new(|s| s.settle_after_days, |s, v| s.settle_after_days = v)
                max=MAX_SETTLE_DAYS
            />
            <SwitchRow
                entry=&index::SETTLE_ON_MERGE
                binding=Server::new(|s| s.settle_on_merge, |s, v| s.settle_on_merge = v)
            />
        </Block>
    }
}

#[component]
fn NewThreads() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let config = Signal::derive(move || app.shell.settings.with(|s| s.default_config.clone()));
    let changed =
        Signal::derive(move || config.with(|config| *config != Settings::default().default_config));
    view! {
        <Block title={t!("New threads", "Nouveaux fils")}>
            <Row
                words=&index::NEW_CONFIG changed status wide=true
                on_reset=move |()| saver.apply(status, |s| s.default_config = Settings::default().default_config)
            >
                <ConfigPicker
                    value=config disabled=locked
                    on_change=move |next: RunConfig| {
                        saver.apply(status, move |settings| settings.default_config = next);
                    }
                />
            </Row>
            <ChoiceRow
                entry=&index::NEW_WORKSPACE
                binding=Server::new(|s| s.default_workspace, |s, v| s.default_workspace = v)
                options=vec![(WorkspaceKind::Local, t!("Project folder", "Dossier du projet")), (WorkspaceKind::Worktree, t!("Worktree", "Worktree"))]
            />
        </Block>
    }
}
