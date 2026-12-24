//! Settings: how threads start, and when they are settled.

use super::config::ConfigPicker;
use super::controls::{Group, Setting, SettingField, SwitchSetting, locked};
use super::save::{Status, use_saver};
use crate::app::use_app;
use crate::ui::Segmented;
use leptos::prelude::*;
use rustycrew_proto::{RunConfig, Settings, WorkspaceKind};

/// Beyond ten years the number is a typo.
const MAX_SETTLE_DAYS: u32 = 3650;

/// Days of idleness before a thread is settled. 0 turns it off.
fn parse_days(text: &str) -> Result<u32, String> {
    let wrong =
        || format!("Enter a whole number of days from 0 to {MAX_SETTLE_DAYS}. 0 turns it off.");
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(wrong());
    }
    text.parse::<u32>()
        .ok()
        .filter(|days| *days <= MAX_SETTLE_DAYS)
        .ok_or_else(wrong)
}

fn set_days(text: &str, settings: &mut Settings) -> Result<(), String> {
    settings.settle_after_days = parse_days(text)?;
    Ok(())
}

/// Defaults of new threads, and settling.
#[component]
pub fn Threads() -> impl IntoView {
    let app = use_app();
    view! {
        <NewThreads/>
        <Group title="Settling">
            <SettingField
                label="Settle idle threads after (days)"
                hint="A settled thread leaves the list of active threads and comes back with its next message. 0 turns it off."
                read=|settings: &Settings| settings.settle_after_days.to_string()
                write=set_days
                mono=true
            />
            <SwitchSetting
                label="Settle a thread when its pull request is merged or closed"
                checked=Signal::derive(move || app.shell.settings.with(|s| s.settle_on_merge))
                change=|settings: &mut Settings, on| settings.settle_on_merge = on
            />
        </Group>
    }
}

#[component]
fn NewThreads() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let config_status = RwSignal::new(Status::Idle);
    let workspace_status = RwSignal::new(Status::Idle);
    let config = Signal::derive(move || app.shell.settings.with(|s| s.default_config.clone()));
    let workspace = Signal::derive(move || app.shell.settings.with(|s| s.default_workspace));
    view! {
        <Group title="New threads">
            <Setting label="Agent, model and permissions" status=config_status
                hint="Used when you start a thread. You can change them for each thread.">
                <ConfigPicker
                    value=config disabled=locked
                    on_change=move |next: RunConfig| {
                        saver.apply(config_status, move |settings| settings.default_config = next);
                    }
                />
            </Setting>
            <Setting label="Where threads work" status=workspace_status
                hint="A worktree gives the thread its own branch and folder, so threads do not step on each other.">
                <Segmented
                    label="Where threads work"
                    options=vec![(WorkspaceKind::Local, "Project folder"), (WorkspaceKind::Worktree, "Worktree")]
                    value=workspace disabled=locked
                    on_change=move |kind| {
                        saver.apply(workspace_status, move |settings| settings.default_workspace = kind);
                    }
                />
            </Setting>
        </Group>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_whole_numbers_within_range() {
        for (text, expected) in [
            ("7", Some(7)),
            (" 14 ", Some(14)),
            ("0", Some(0)),
            ("007", Some(7)),
            ("3650", Some(3650)),
            ("3651", None),
            ("", None),
            ("  ", None),
            ("-1", None),
            ("+1", None),
            ("1.5", None),
            ("1e3", None),
            ("seven", None),
            ("99999999999999999999", None),
            ("\u{0663}", None),
        ] {
            assert_eq!(parse_days(text).ok(), expected, "{text:?}");
        }
    }

    #[test]
    fn a_wrong_number_names_the_range() {
        let error = parse_days("x").unwrap_err();
        assert!(error.contains("0 to 3650"), "{error}");
    }

    #[test]
    fn saving_days_changes_only_that_field() {
        let mut settings = Settings::default();
        let before = settings.clone();
        assert!(set_days("x", &mut settings).is_err());
        assert_eq!(settings, before);
        set_days("30", &mut settings).unwrap();
        assert_eq!(settings.settle_after_days, 30);
        settings.settle_after_days = before.settle_after_days;
        assert_eq!(settings, before);
    }
}
