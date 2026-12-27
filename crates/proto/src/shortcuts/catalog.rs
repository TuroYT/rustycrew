//! Every command there is, with its default shortcuts.

/// A command. Its effect is given by the component that has it on screen, through
/// `Commands::on`.
#[derive(Debug)]
pub struct Spec {
    /// What the rules in `Settings::keybinding_rules` name.
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    /// Keys and where they apply, see `When`. The first that the browser lets through is the
    /// one shown on screen.
    pub keys: &'static [(&'static str, &'static str)],
}

const fn spec(
    id: &'static str,
    group: &'static str,
    title: &'static str,
    keys: &'static [(&'static str, &'static str)],
) -> Spec {
    Spec {
        id,
        group,
        title,
        keys,
    }
}

/// What has the focus in these two gets the keys first.
const PAGE: &str = "!terminalFocus && !browserFocus";
const TERMINAL: &str = "terminalFocus";

/// Browsers keep Ctrl+N, Ctrl+T, Ctrl+W and Ctrl+1 to 9 for themselves unless the client runs
/// as an app of its own, hence a second shortcut with Alt for those.
pub const CATALOG: &[Spec] = &[
    spec(
        "palette.open",
        "General",
        "Open the command palette",
        &[("mod+k", "")],
    ),
    spec(
        "settings.open",
        "General",
        "Open settings",
        &[("mod+,", PAGE)],
    ),
    spec("usage.open", "General", "Open usage", &[("mod+u", PAGE)]),
    spec("schedules.open", "General", "Open scheduled tasks", &[]),
    spec("pull_requests.open", "General", "Open pull requests", &[]),
    spec(
        "theme.choose",
        "General",
        "Choose a theme",
        &[("mod+alt+a", PAGE)],
    ),
    spec(
        "theme.next",
        "General",
        "Switch between light, dark and system theme",
        &[("mod+alt+shift+a", PAGE)],
    ),
    spec(
        "modal.close",
        "General",
        "Close settings or usage",
        &[("escape", "modalOpen && !editableFocus")],
    ),
    spec(
        "sidebar.toggle",
        "Layout",
        "Show or hide the sidebar",
        &[(
            "mod+b",
            "!terminalFocus && !browserFocus && !composerSelection",
        )],
    ),
    spec("sidebar.filter", "Layout", "Search in the sidebar", &[]),
    spec("area.next", "Layout", "Go to the next area", &[("f6", "")]),
    spec(
        "area.previous",
        "Layout",
        "Go to the previous area",
        &[("shift+f6", "")],
    ),
    spec("nav.back", "Layout", "Go back", &[("mod+[", PAGE)]),
    spec("nav.forward", "Layout", "Go forward", &[("mod+]", PAGE)]),
    spec(
        "panel.toggle",
        "Layout",
        "Show or hide the right panel",
        &[("mod+alt+b", "")],
    ),
    spec(
        "panel.maximize",
        "Layout",
        "Maximize the right panel, or restore it",
        &[("mod+alt+e", "rightPanelOpen")],
    ),
    spec(
        "panel.new",
        "Layout",
        "Open something in the right panel",
        &[
            ("mod+t", "rightPanelOpen && !terminalFocus"),
            ("alt+t", "rightPanelOpen && !terminalFocus"),
        ],
    ),
    spec(
        "panel.close",
        "Layout",
        "Close the tab of the right panel",
        &[
            ("mod+w", "rightPanelOpen && !terminalFocus"),
            ("alt+x", "rightPanelOpen && !terminalFocus"),
        ],
    ),
    spec(
        "panel.reopen",
        "Layout",
        "Reopen the last closed tab",
        &[
            ("mod+shift+t", "rightPanelOpen && !terminalFocus"),
            ("alt+shift+t", "rightPanelOpen && !terminalFocus"),
        ],
    ),
    spec(
        "panel.diff",
        "Layout",
        "Show or hide changes",
        &[("mod+d", PAGE)],
    ),
    spec("panel.files", "Layout", "Show or hide files", &[]),
    spec("panel.crew", "Layout", "Show or hide the crew", &[]),
    spec(
        "details.toggle",
        "Layout",
        "Show or hide the thread details",
        &[(
            "mod+shift+b",
            "threadOpen && !terminalFocus && !browserFocus",
        )],
    ),
    spec("files.go", "Project", "Go to a file", &[("mod+p", PAGE)]),
    spec(
        "project.search",
        "Project",
        "Search in the project's files",
        &[("mod+shift+f", PAGE)],
    ),
    spec("project.add", "Project", "Add a project", &[]),
    spec("sessions.import", "Project", "Import Claude sessions", &[]),
    spec(
        "drawer.toggle",
        "Terminal",
        "Show or hide the terminal",
        &[("mod+j", "")],
    ),
    spec(
        "terminal.new",
        "Terminal",
        "Open a new terminal",
        &[("mod+n", TERMINAL), ("alt+n", TERMINAL)],
    ),
    spec(
        "terminal.split",
        "Terminal",
        "Split the terminal side by side",
        &[("mod+d", TERMINAL)],
    ),
    spec(
        "terminal.split_vertical",
        "Terminal",
        "Split the terminal top and bottom",
        &[("mod+shift+d", TERMINAL)],
    ),
    spec(
        "terminal.close",
        "Terminal",
        "Close the terminal",
        &[("mod+w", TERMINAL), ("alt+x", TERMINAL)],
    ),
    spec(
        "terminal.next",
        "Terminal",
        "Next terminal",
        &[("ctrl+alt+]", TERMINAL)],
    ),
    spec(
        "terminal.previous",
        "Terminal",
        "Previous terminal",
        &[("ctrl+alt+[", TERMINAL)],
    ),
    spec(
        "thread.new",
        "Threads",
        "New thread",
        &[("mod+n", PAGE), ("alt+n", PAGE), ("mod+shift+o", PAGE)],
    ),
    spec(
        "thread.new_here",
        "Threads",
        "New thread in this project",
        &[("mod+shift+n", PAGE), ("alt+shift+n", PAGE)],
    ),
    spec(
        "thread.new_without_project",
        "Threads",
        "New thread without a project",
        &[("mod+alt+n", PAGE)],
    ),
    spec(
        "thread.next",
        "Threads",
        "Next thread",
        &[("mod+shift+]", PAGE), ("alt+arrowdown", PAGE)],
    ),
    spec(
        "thread.previous",
        "Threads",
        "Previous thread",
        &[
            ("mod+shift+[", PAGE),
            (
                "alt+arrowup",
                "!terminalFocus && !browserFocus && !(composerFocus && composerEmpty)",
            ),
        ],
    ),
    spec(
        "thread.waiting",
        "Threads",
        "Go to the thread that has waited longest",
        &[("alt+w", PAGE)],
    ),
    spec(
        "thread.jump.1",
        "Threads",
        "Go to thread 1",
        &[
            (
                "mod+1",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+1",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.2",
        "Threads",
        "Go to thread 2",
        &[
            (
                "mod+2",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+2",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.3",
        "Threads",
        "Go to thread 3",
        &[
            (
                "mod+3",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+3",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.4",
        "Threads",
        "Go to thread 4",
        &[
            (
                "mod+4",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+4",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.5",
        "Threads",
        "Go to thread 5",
        &[
            (
                "mod+5",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+5",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.6",
        "Threads",
        "Go to thread 6",
        &[
            (
                "mod+6",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+6",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.7",
        "Threads",
        "Go to thread 7",
        &[
            (
                "mod+7",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+7",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.8",
        "Threads",
        "Go to thread 8",
        &[
            (
                "mod+8",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+8",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.9",
        "Threads",
        "Go to thread 9",
        &[
            (
                "mod+9",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+9",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.undo",
        "Threads",
        "Undo the last change to a thread",
        &[("mod+z", "!editableFocus && !terminalFocus && !browserFocus")],
    ),
    spec(
        "thread.stop",
        "This thread",
        "Stop the turn",
        &[(
            "escape",
            "!modalOpen && !terminalFocus && !browserFocus && (!editableFocus || composerFocus && composerEmpty)",
        )],
    ),
    spec(
        "thread.find",
        "This thread",
        "Find in the conversation",
        &[("mod+f", "!terminalFocus && !browserFocus && !findFocus")],
    ),
    spec(
        "thread.settle",
        "This thread",
        "Settle or reopen",
        &[("mod+shift+s", PAGE)],
    ),
    spec(
        "thread.pin",
        "This thread",
        "Pin or unpin",
        &[("mod+shift+p", PAGE)],
    ),
    spec("thread.rename", "This thread", "Rename", &[("f2", PAGE)]),
    spec("thread.archive", "This thread", "Archive", &[]),
    spec("thread.delete", "This thread", "Delete", &[]),
    spec(
        "thread.copy_link",
        "This thread",
        "Copy the link to the thread",
        &[("mod+shift+c", PAGE)],
    ),
    spec(
        "thread.copy_pr",
        "This thread",
        "Copy the number of the pull request",
        &[("mod+shift+k", PAGE)],
    ),
    spec(
        "thread.open_editor",
        "This thread",
        "Open the folder in your editor",
        &[("mod+o", PAGE)],
    ),
    spec(
        "composer.focus",
        "Message",
        "Write a message",
        &[("mod+i", "!browserFocus")],
    ),
    spec(
        "composer.model",
        "Message",
        "Choose the model",
        &[("mod+shift+m", PAGE)],
    ),
    spec(
        "composer.effort",
        "Message",
        "Choose the reasoning effort",
        &[("mod+shift+e", PAGE)],
    ),
    spec(
        "composer.effort_lower",
        "Message",
        "Lower the reasoning effort",
        &[("ctrl+shift+,", PAGE)],
    ),
    spec(
        "composer.effort_raise",
        "Message",
        "Raise the reasoning effort",
        &[("ctrl+shift+.", PAGE)],
    ),
    spec(
        "composer.permissions",
        "Message",
        "Choose the permission mode",
        &[("mod+shift+a", PAGE)],
    ),
    spec(
        "composer.plan",
        "Message",
        "Plan first, or not",
        &[("alt+p", PAGE)],
    ),
    spec(
        "composer.workspace",
        "Message",
        "Choose where the thread works",
        &[("mod+shift+x", PAGE)],
    ),
    spec(
        "composer.branch",
        "Message",
        "Choose the branch",
        &[("mod+shift+g", PAGE)],
    ),
    spec(
        "composer.previous_worktree",
        "Message",
        "Use the previous worktree again",
        &[("mod+shift+l", PAGE)],
    ),
    spec("composer.attach", "Message", "Attach files", &[]),
    spec(
        "composer.dictate",
        "Message",
        "Dictate, or stop dictating",
        &[("mod+alt+m", PAGE)],
    ),
    spec(
        "composer.stash",
        "Message",
        "Put the message aside, or take it back",
        &[("mod+s", PAGE)],
    ),
    spec(
        "composer.send_and_next",
        "Message",
        "Send and go to the next thread",
        &[("mod+enter", "composerFocus && threadOpen && !turnRunning")],
    ),
    spec(
        "composer.send_other",
        "Message",
        "Send the other way: queue instead of steer, or the reverse",
        &[("mod+enter", "composerFocus && threadOpen && turnRunning")],
    ),
    spec(
        "composer.send_background",
        "Message",
        "Start the thread and stay here",
        &[(
            "mod+enter",
            "composerFocus && draftThreadRoute && !threadOpen",
        )],
    ),
    spec(
        "composer.send_and_new",
        "Message",
        "Start the thread and write another one",
        &[("mod+alt+enter", "composerFocus && draftThreadRoute")],
    ),
    spec(
        "queue.steer",
        "Message",
        "Send the first queued message now",
        &[(
            "mod+shift+enter",
            "threadOpen && !terminalFocus && !browserFocus",
        )],
    ),
    spec(
        "queue.edit",
        "Message",
        "Edit the last queued message",
        &[("alt+arrowup", "composerFocus && composerEmpty")],
    ),
    spec(
        "usage.cost",
        "Usage",
        "Show the cost",
        &[("c", "usagePageOpen && !editableFocus")],
    ),
    spec(
        "usage.tokens",
        "Usage",
        "Show the tokens",
        &[("t", "usagePageOpen && !editableFocus")],
    ),
    spec(
        "usage.limits",
        "Usage",
        "Show the limits",
        &[("l", "usagePageOpen && !editableFocus")],
    ),
    spec(
        "usage.day",
        "Usage",
        "Show the past day",
        &[("mod+shift+1", "usagePageOpen")],
    ),
    spec(
        "usage.week",
        "Usage",
        "Show 7 days",
        &[("mod+shift+2", "usagePageOpen")],
    ),
    spec(
        "usage.month",
        "Usage",
        "Show 30 days",
        &[("mod+shift+3", "usagePageOpen")],
    ),
    spec(
        "usage.quarter",
        "Usage",
        "Show 90 days",
        &[("mod+shift+4", "usagePageOpen")],
    ),
];
