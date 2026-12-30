//! Every row of the settings that the search in the navigation can find.
//!
//! A row takes its title, its description and its anchor from here, so the search and the
//! page cannot disagree. Rows that exist once per agent, project or device are not listed.

use crate::router::Section;

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub section: Section,
    /// The anchor of the row on its page. Unique.
    pub id: &'static str,
    pub title: &'static str,
    /// Empty when the title says it all.
    pub hint: &'static str,
}

macro_rules! entries {
    ($($name:ident = $section:ident, $id:literal, $title:literal, $hint:literal;)+) => {
        $(pub const $name: Entry = Entry {
            section: Section::$section, id: $id, title: $title, hint: $hint,
        };)+
        /// In the order of the pages.
        pub const ALL: &[&Entry] = &[$(&$name),+];
    };
}

entries! {
    NOTIFICATIONS = General, "notifications", "Thread notifications",
        "System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while the page is hidden.";
    NOTIFY_WAITING = General, "notify-waiting", "Only when a thread needs you",
        "Approvals, questions and failures. Finished turns stay quiet.";
    NOTIFY_IN_APP = General, "notify-in-app", "In-app notifications",
        "Show a toast when another thread finishes, fails, or needs input or approval while you are in another thread.";
    NOTIFY_SOUND = General, "notify-sound", "Sounds",
        "A short sound when a thread finishes, fails, or needs input or approval. Applies to this device.";
    NOTIFY_SOUND_TRY = General, "notify-sound-try", "Try the sounds",
        "One for a finished turn, one for a thread that needs you.";
    PROJECT_ORDER = General, "project-order", "Project order",
        "Order of projects in the sidebar project picker and command palette.";
    WORKING_SHELF = General, "working-shelf", "Working section",
        "Fold working and monitoring threads into a Working section.";
    CONFIRM_UNPIN = General, "confirm-unpin", "Unpin confirmation",
        "Ask before unpinning a thread from the pinned section.";
    CONFIRM_ARCHIVE = General, "confirm-archive", "Archive confirmation",
        "Require a second click on the inline archive action before a thread is archived.";
    CONFIRM_DELETE = General, "confirm-delete", "Delete confirmation",
        "Ask before deleting a thread and its chat history.";
    CONFIRM_TERMINAL = General, "confirm-terminal", "Terminal close confirmation",
        "Ask before closing terminals and stopping their running processes.";
    USAGE_USED = General, "usage-used", "Show usage consumed",
        "Fill usage limit bars from 0% to 100% used instead of draining the remaining allowance.";
    TIME_FORMAT = General, "time-format", "Time format",
        "System default follows your browser or OS clock preference.";
    AGENT_TOOLS = General, "agent-tools", "Give agents the RustyCrew tools",
        "Lets an agent list threads, hand work to another thread and schedule prompts.";
    DICTATION_KEY = General, "dictation-key", "OpenRouter key",
        "Kept on the machine in a file that only you can read. It is never shown again.";
    DICTATION_MODELS = General, "dictation-models", "Models on offer",
        "Reads the list from OpenRouter, with your key.";
    DICTATION_LIVE = General, "dictation-live", "Model while you speak",
        "Writes the words as they are said. OpenRouter counts the time it is connected, silence included.";
    DICTATION_PIECES = General, "dictation-pieces", "Model after a pause",
        "Writes each piece of sound when there is no live model or it does not answer.";
    DICTATION_LANGUAGE = General, "dictation-language", "Spoken language",
        "A code such as fr or en. Empty lets the model find out.";
    BROWSER_AGENTS = General,"browser-agents", "Agents may use the browser",
        "An agent can open pages in the panel of its thread, look at them and act on them. It asks first as its permission mode says, and only looks in plan mode. A project can say otherwise.";
    BROWSER_LINKS = General, "browser-links", "Links to localhost open in",
        "Links in messages and terminals to servers of the machine. Hold Ctrl or Cmd on a link in a message to use your own browser for once. Applies to this device.";
    BROWSER_SEARCH = General, "browser-search", "Search engine",
        "For words typed in the address field of a page.";
    BROWSER_PATH = General, "browser-path", "Browser program",
        "The path of a Chrome, Chromium, Edge or Brave on the machine, which gets a profile of its own. Empty takes the first one found.";
    SHELL = General, "shell", "Shell for terminals",
        "A path or a command name. Empty uses your login shell, or PowerShell on Windows.";
    IMPORT_T3 = General, "import-t3", "Import from T3 Code",
        "Takes over its projects, agents, settings and keyboard shortcuts. A preview shows every change first.";

    APP_NOTICES = General, "app-notices", "Notifications on this phone",
        "News when a thread finishes, fails, or needs input or approval, also while the app is closed. RustyCrew then stays connected to your machines, shows that it does, and uses some battery all day. A machine that sleeps or that this phone cannot reach tells its news later.";
    APP_NOTICES_BLOCKED = General, "app-notices-blocked", "Android blocks these notifications",
        "Allow notifications for RustyCrew in the settings of Android.";
    APP_NOTICES_WAITING = General, "app-notices-waiting", "Only when a thread needs you",
        "Approvals, questions and failures. Finished turns stay quiet.";
    APP_BATTERY = General, "app-battery", "Battery optimization",
        "Many phones stop apps that stay in the background, to save battery. An exemption keeps RustyCrew connected.";
    APP_WATCHED = General, "app-watched", "Machines", "";
    APP_LOCK = General, "app-lock", "App lock",
        "Ask for the fingerprint, the face or the PIN of this phone when RustyCrew opens, and after a minute away from it. Notifications then leave out the command that an agent wants to run.";
    APP_VERSION = General, "app-version", "Version of the app",
        "The button asks GitHub for a newer one. Nothing is asked before you press it, and nothing is installed before you agree.";

    MODE = Appearance, "mode", "Color scheme", "";
    THEMES = Appearance, "themes", "Themes",
        "Pick a palette for light mode and one for dark mode.";
    CONTRAST = Appearance, "contrast", "Contrast",
        "Adjust the contrast of colors and borders across the interface.";
    SHARED_PANEL = Appearance, "shared-panel", "Shared panel width",
        "Use one right panel width in every thread. When off, each thread keeps its own width.";
    CHAT_WIDTH = Appearance, "chat-width", "Chat width",
        "Set how wide messages and the composer can grow on large screens.";
    EFFORT_DISPLAY = Appearance, "effort-display", "Effort display",
        "Show reasoning effort in the composer as its name, such as High, or as bars.";
    MOTION = Appearance, "motion", "Motion",
        "How much panels, menus and messages move. Reduced only lets them fade. It is off while your system asks for less movement.";
    COMPOSER_CONTEXT = Appearance, "composer-context", "Composer context",
        "Keep branch and worktree controls below the composer after a thread starts.";
    INTERFACE_SIZE = Appearance, "interface-size", "Interface text size",
        "Scales the whole interface.";
    PROMPT_SIZE = Appearance, "prompt-size", "Message text size",
        "The size of messages and of what you type in the composer.";
    CODE_SIZE = Appearance, "code-size", "Code text size", "Code blocks, diffs and files.";
    TERMINAL_SIZE = Appearance, "terminal-size", "Terminal text size", "";
    INTERFACE_FONT = Appearance, "interface-font", "Interface font",
        "Put before the default fonts. Use the name of a font installed on this device.";
    PROMPT_FONT = Appearance, "prompt-font", "Prompt font",
        "For messages and the composer. Empty follows the interface font.";
    CODE_FONT = Appearance, "code-font", "Code font", "For code, diffs and files.";
    TERMINAL_FONT = Appearance, "terminal-font", "Terminal font",
        "Empty follows the code font.";
    FONT_SMOOTHING = Appearance, "font-smoothing", "Font smoothing",
        "Render text with crisper edges. Turn it off if text looks thin.";
    WRAP_CODE = Appearance, "wrap-code", "Word wrap",
        "Wrap long lines of code instead of scrolling sideways.";

    SEND_KEY = Chat, "send-key", "Send shortcut", "Choose when Enter sends a prompt or inserts a new line.";
    FOLLOW_UP = Chat, "follow-up", "Follow-up behavior",
        "Queue follow-ups while the agent runs or steer the current run. Press Alt+Enter to do the opposite for one message.";
    TOOL_CALLS = Chat, "tool-calls", "Tool calls in chat",
        "Choose which tool calls the conversation shows.";
    OPEN_AT_LAST = Chat, "open-at-last", "Open threads at your last message",
        "Start at the message you sent last instead of the end of the thread.";
    RESIZE_IMAGES = Chat, "resize-images", "Resize image attachments",
        "Shrink large images before they are sent, to spare tokens.";
    DEFAULT_EDITOR = Chat, "default-editor", "Open file links in",
        "The editor that \"Open in\" uses.";

    DIFF_LAYOUT = Diffs, "diff-layout", "Diff layout", "Show changes in one column or side by side.";
    DIFF_COLORS = Diffs, "diff-colors", "Diff colors",
        "Blue and orange stay readable with red-green color blindness.";
    DIFF_WHITESPACE = Diffs, "diff-whitespace", "Hide whitespace changes",
        "Leave out lines that only differ in spaces and tabs.";
    DIFF_COLLAPSED = Diffs, "diff-collapsed", "Collapse files by default",
        "Open the changes with every file folded.";
    PROACTIVE_PANELS = Diffs, "proactive-panels", "Open changes panels proactively",
        "Open the changes or the pull request when a turn made some.";

    AUTO_SETTLE = Threads, "auto-settle", "Settle idle threads after",
        "A settled thread leaves the list of active threads and comes back with its next message. 0 turns it off.";
    SETTLE_ON_MERGE = Threads, "settle-on-merge", "Settle when the pull request ends",
        "Settle a thread when its pull request is merged or closed.";
    AUTO_RESUME = Threads, "auto-resume", "Resume when the usage limit resets",
        "A thread stopped by the usage limit goes on by itself once the limit is over. It never uses a reset or extra credit.";
    RESUME_AFTER_RESTART = Threads, "resume-after-restart", "Resume after a restart",
        "Threads that were still working when RustyCrew closed go on by themselves once it starts again, one after the other. Threads you stopped stay stopped.";
    NEW_CONFIG = Threads, "new-config", "Agent, model and permissions",
        "Used when you start a thread. You can change them for each thread.";
    NEW_WORKSPACE = Threads, "new-workspace", "Where threads work",
        "A worktree gives the thread its own branch and folder, so threads do not step on each other.";

    GIT_INSTRUCTIONS = SourceControl, "commit-instructions", "Commit and pull request instructions",
        "Added to what the agent is told when it writes a commit message or a pull request.";
    GIT_WRITER = SourceControl, "writer", "Who writes them",
        "An agent names new threads and drafts commit messages and pull requests. Without one, Claude Code names its threads with Haiku, other threads keep their first words, and messages come from the file names.";
    GIT_BRANCH_PREFIX = Worktrees, "branch-prefix", "Branch prefix",
        "Put before the name of the branches that threads create.";
    GIT_WORKTREE_ROOT = Worktrees, "worktree-root", "Worktree folder",
        "Where worktrees go. Empty uses the RustyCrew data folder.";

    CONNECT = Access, "connect", "Connect server",
        "Lists this machine on a Connect server, where you sign in from any device.";
    CONNECT_BROWSERS = Access, "connect-browsers", "Browsers through Connect",
        "A browser runs the pages that your Connect server sends it, so whoever controls that server could change them. The app does not depend on it.";
}

/// Rows that only the Android app has.
const OF_APP: [&Entry; 3] = [&APP_NOTICES, &APP_LOCK, &APP_VERSION];
/// Rows that the app has only after a choice in another one.
const HIDDEN_ROWS: [&Entry; 4] = [
    &APP_NOTICES_BLOCKED,
    &APP_NOTICES_WAITING,
    &APP_BATTERY,
    &APP_WATCHED,
];
/// Rows about what a browser does and the app does itself.
const OF_BROWSER: [&Entry; 2] = [&NOTIFICATIONS, &NOTIFY_WAITING];

/// Rows that match `query`, the best first: a title that starts with the words, then any
/// title, then a description or the name of the page. Every word must be found.
pub fn search(query: &str, in_app: bool) -> Vec<&'static Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, &'static Entry)> = ALL
        .iter()
        .filter(|entry| {
            let others = if in_app { &OF_BROWSER[..] } else { &OF_APP };
            !others.contains(entry) && !HIDDEN_ROWS.contains(entry)
        })
        .filter_map(|entry| {
            let title = entry.title.to_lowercase();
            let rest = format!("{} {}", entry.hint, entry.section.label()).to_lowercase();
            let all = |text: &str| words.iter().all(|word| text.contains(word.as_str()));
            let rank = if title.starts_with(words[0].as_str()) && all(&title) {
                0
            } else if all(&title) {
                1
            } else if all(&format!("{title} {rest}")) {
                2
            } else {
                return None;
            };
            Some((rank, *entry))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn anchors_are_unique_and_titles_not_empty() {
        let mut seen = HashSet::new();
        for entry in ALL {
            assert!(seen.insert(entry.id), "{} is used twice", entry.id);
            assert!(!entry.title.is_empty() && !entry.id.contains(' '));
        }
    }

    #[test]
    fn no_text_names_the_upstream_product() {
        // But for the row that imports from it.
        for entry in ALL.iter().filter(|entry| entry.id != IMPORT_T3.id) {
            for text in [entry.title, entry.hint] {
                assert!(!text.contains("T3"), "{text}");
            }
        }
    }

    #[test]
    fn an_empty_search_finds_nothing() {
        assert!(search("", false).is_empty());
        assert!(search("   ", false).is_empty());
    }

    #[test]
    fn titles_rank_before_descriptions() {
        let found = search("confirmation", false);
        assert!(found.len() >= 4);
        assert!(
            found
                .iter()
                .take(4)
                .all(|e| e.title.contains("confirmation"))
        );
        let found = search("pull request", false);
        let first_title = found
            .iter()
            .position(|e| !e.title.to_lowercase().contains("pull request"));
        let last_title = found
            .iter()
            .rposition(|e| e.title.to_lowercase().contains("pull request"));
        if let (Some(first), Some(last)) = (first_title, last_title) {
            assert!(last < first, "titles come first");
        }
    }

    #[test]
    fn every_word_must_match_and_case_does_not_matter() {
        assert_eq!(
            search("SHELL terminals", false).first().map(|e| e.id),
            Some("shell")
        );
        assert!(search("shell zzzz", false).is_empty());
        assert!(search("é", false).is_empty());
    }

    #[test]
    fn rows_of_the_app_are_found_only_there() {
        let has = |in_app| search("app lock", in_app).contains(&&APP_LOCK);
        assert!(has(true) && !has(false));
        // Each has its own notifications.
        let first = |in_app| search("notifications", in_app)[0].id;
        assert_eq!(
            (first(true), first(false)),
            ("app-notices", "notifications")
        );
    }

    #[test]
    fn the_page_name_finds_its_rows() {
        let found = search("worktrees", false);
        assert!(found.iter().any(|e| e.section == Section::Worktrees));
        let diffs = search("diff", false);
        assert!(diffs.iter().any(|e| e.id == "diff-layout"));
    }
}
