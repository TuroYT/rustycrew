//! The numbers that show on the rows while the key that goes with them is held.

use super::state::visible;
use crate::app::App;
use crate::thread_actions::JUMPS;
use leptos::prelude::*;
use std::time::Duration;

/// A press shorter than this is a shortcut on its way, not a question.
const HELD: Duration = Duration::from_millis(200);

/// The key to hold for a shortcut as it is written: `Alt+1`, `⌘1`.
fn modifier(shortcut: &str) -> Option<&'static str> {
    let keys = [
        ("Alt", "Alt"),      // not translated
        ("⌥", "Alt"),        // not translated
        ("⌘", "Meta"),       // not translated
        ("Ctrl", "Control"), // not translated
        ("⌃", "Control"),    // not translated
    ];
    let mut found = keys.into_iter().filter(|(sign, _)| shortcut.contains(sign));
    let key = found.next()?.1;
    // Two keys to hold are never pressed at once: no numbers rather than wrong ones.
    // Shift as a shortcut writes it, in each language and on a Mac.
    let shifted = shortcut.contains("Shift") // not translated
        || shortcut.contains("Maj") // not translated
        || shortcut.contains('⇧');
    (found.next().is_none() && !shifted).then_some(key)
}

pub fn follow(app: App) {
    let jumps = app.sidebar.jumps;
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
        if jumps.try_get_untracked().flatten().is_some() {
            jumps.set(None);
        }
    };
    let pressed = window_event_listener(leptos::ev::keydown, move |event| {
        if event.repeat() {
            return;
        }
        stop();
        let shown = untrack(|| app.commands.shortcut(JUMPS[0]));
        let wanted = shown.as_deref().and_then(modifier);
        if wanted != Some(event.key().as_str()) {
            return;
        }
        let show = move || {
            let mut rows = visible(app);
            rows.truncate(JUMPS.len());
            jumps.set(Some(rows));
        };
        timer.set_value(set_timeout_with_handle(show, HELD).ok());
    });
    let released = window_event_listener(leptos::ev::keyup, move |_| stop());
    let left = window_event_listener(leptos::ev::blur, move |_| stop());
    on_cleanup(move || {
        stop();
        pressed.remove();
        released.remove();
        left.remove();
    });
}

#[cfg(test)]
mod tests {
    use super::modifier;

    #[test]
    fn the_key_to_hold_follows_the_shortcut() {
        assert_eq!(modifier("Alt+1"), Some("Alt"));
        assert_eq!(modifier("Ctrl+1"), Some("Control"));
        assert_eq!(modifier("⌘1"), Some("Meta"));
        assert_eq!(modifier("⌥1"), Some("Alt"));
        assert_eq!(modifier("Ctrl+Alt+1"), None);
        assert_eq!(modifier("Alt+Shift+1"), None);
        assert_eq!(modifier("Alt+Maj+1"), None);
        assert_eq!(modifier("F5"), None);
        assert_eq!(modifier(""), None);
    }
}
