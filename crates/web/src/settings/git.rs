//! Settings: git.

use super::config::{agent_options, model_options};
use super::controls::{Group, Setting, SettingField, locked};
use super::save::{Status, use_saver};
use crate::app::use_app;
use crate::ui::{Select, SelectOption};
use leptos::prelude::*;
use rustycrew_proto::{AgentId, Settings, WriterConfig};

const MAX_PREFIX_CHARS: usize = 40;

/// A prefix that git accepts at the start of a branch name, such as `crew/`.
fn check_prefix(text: &str) -> Result<String, String> {
    let prefix = text.trim();
    let bad_char = prefix
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(*c));
    let problem = if prefix.chars().count() > MAX_PREFIX_CHARS {
        Some(format!("Use at most {MAX_PREFIX_CHARS} characters."))
    } else if let Some(c) = bad_char {
        Some(format!("Git branch names cannot contain {}.", describe(c)))
    } else if prefix.starts_with(['-', '/', '.']) {
        Some("A branch name cannot start with -, / or a dot.".to_owned())
    } else if ["..", "@{", "//", "/."]
        .iter()
        .any(|bad| prefix.contains(bad))
    {
        Some(
            "A branch name cannot contain .., @{, // or a component that starts with a dot."
                .to_owned(),
        )
    } else if prefix.ends_with('.') || prefix.ends_with(".lock") {
        Some("A branch name cannot end with a dot or .lock.".to_owned())
    } else {
        None
    };
    problem.map_or_else(|| Ok(prefix.to_owned()), Err)
}

fn describe(c: char) -> String {
    if c.is_whitespace() {
        "spaces".to_owned()
    } else if c.is_control() {
        "control characters".to_owned()
    } else {
        format!("\"{c}\"")
    }
}

/// An absolute path, a path under the home folder, or nothing.
fn check_folder(text: &str) -> Result<String, String> {
    let folder = text.trim();
    let windows_drive = folder.chars().nth(1) == Some(':')
        && folder
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
    let absolute =
        folder.starts_with('/') || folder == "~" || folder.starts_with("~/") || windows_drive;
    if folder.is_empty() || absolute {
        Ok(folder.to_owned())
    } else {
        Err("Use an absolute path such as /home/you/worktrees, or leave it empty.".to_owned())
    }
}

/// Branch prefix, worktree folder, the writer of titles and commit messages, instructions.
#[component]
pub fn SourceControl() -> impl IntoView {
    view! {
        <Group title="Titles and commit messages">
            <Writer/>
            <SettingField
                label="Instructions for commit messages and pull requests"
                hint="Added to every request, for example the language, the format or what to leave out. Press Ctrl+Enter to save."
                read=|settings: &Settings| settings.commit_instructions.clone()
                write=|text: &str, settings: &mut Settings| {
                    settings.commit_instructions = text.trim().to_owned();
                    Ok(())
                }
                rows=5
            />
        </Group>
    }
}

/// Names and places of the branches that threads work on.
#[component]
pub fn Worktrees() -> impl IntoView {
    view! {
        <Group title="Branches and worktrees">
            <SettingField
                label="Branch prefix"
                hint="New threads in a worktree get a branch named with this prefix, such as crew/fix-login."
                read=|settings: &Settings| settings.branch_prefix.clone()
                write=|text: &str, settings: &mut Settings| {
                    settings.branch_prefix = check_prefix(text)?;
                    Ok(())
                }
                mono=true placeholder="crew/"
            />
            <SettingField
                label="Worktree folder"
                hint="Where worktrees are created. Empty uses the RustyCrew data folder. Existing worktrees stay where they are."
                read=|settings: &Settings| settings.worktree_root.clone()
                write=|text: &str, settings: &mut Settings| {
                    settings.worktree_root = check_folder(text)?;
                    Ok(())
                }
                mono=true placeholder="/home/you/worktrees"
            />
        </Group>
    }
}

/// Which agent names threads and drafts commit messages.
#[component]
fn Writer() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let writer = Memo::new(move |_| app.shell.settings.with(|s| s.writer.clone()));
    let agents = Signal::derive(move || {
        let current = writer.with(|w| w.as_ref().map(|w| w.agent.clone()));
        let mut options = vec![SelectOption::new("", "None, use simple rules")];
        app.shell
            .agents
            .with(|agents| options.extend(agent_options(agents, current.as_ref())));
        options
    });
    let models = Signal::derive(move || {
        let writer = writer.get();
        let agent = writer.as_ref().and_then(|w| app.shell.agent(&w.agent));
        app.shell.settings.with(|settings| {
            model_options(
                agent.as_ref(),
                &settings.agents,
                writer.as_ref().and_then(|w| w.model.as_deref()),
            )
        })
    });
    let pick_agent = move |id: String| {
        saver.apply(status, move |settings| {
            settings.writer = (!id.is_empty()).then(|| WriterConfig {
                agent: AgentId::new(id),
                model: None,
            });
        });
    };
    let pick_model = move |model: String| {
        saver.apply(status, move |settings| {
            if let Some(writer) = &mut settings.writer {
                writer.model = (!model.is_empty()).then_some(model);
            }
        });
    };
    view! {
        <Setting
            label="Who writes them" status
            hint="An agent names new threads and drafts commit messages and pull requests. Without one, titles come from your first words and messages from the file names."
        >
            <div class="config-picker">
                <Select
                    label="Writer" disabled=locked options=agents
                    value=Signal::derive(move || writer.with(|w| w.as_ref().map(|w| w.agent.to_string()).unwrap_or_default()))
                    on_change=pick_agent
                />
                <Show when=move || writer.with(Option::is_some)>
                    <Select
                        label="Writer model" disabled=locked options=models
                        value=Signal::derive(move || writer.with(|w| w.as_ref().and_then(|w| w.model.clone()).unwrap_or_default()))
                        on_change=pick_model
                    />
                </Show>
            </div>
        </Setting>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_git_accepts() {
        for ok in [
            "",
            "crew/",
            " crew/ ",
            "t3-",
            "team/crew/",
            "a.b/",
            "é/",
            "x",
        ] {
            assert!(check_prefix(ok).is_ok(), "{ok:?}");
        }
        assert_eq!(check_prefix(" crew/ ").unwrap(), "crew/");
    }

    #[test]
    fn prefixes_git_refuses() {
        for bad in [
            "my crew/", "a\tb", "-x/", "/x", ".x/", "a..b", "a@{b", "a//b", "a/.b", "x.", "x.lock",
            "a~", "a^", "a:", "a?", "a*", "a[", "a\\", "a\u{7f}",
        ] {
            assert!(check_prefix(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_length_limit_counts_characters_not_bytes() {
        let at_limit = "é".repeat(MAX_PREFIX_CHARS);
        assert!(at_limit.len() > MAX_PREFIX_CHARS);
        assert!(check_prefix(&at_limit).is_ok());
        assert!(check_prefix(&"é".repeat(MAX_PREFIX_CHARS + 1)).is_err());
    }

    #[test]
    fn folders_are_absolute_or_empty() {
        for ok in ["", "  ", "/srv/w", "~", "~/w", "C:\\w", "d:/w"] {
            assert!(check_folder(ok).is_ok(), "{ok:?}");
        }
        for bad in ["w", "./w", "../w", "~user/w", ":/w", "1:/w"] {
            assert!(check_folder(bad).is_err(), "{bad:?}");
        }
    }
}
