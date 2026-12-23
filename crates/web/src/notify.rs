//! System notifications while the page is hidden.

use crate::app::App;
use crate::router::Route;
use leptos::prelude::*;
use rustycrew_proto::{Thread, ThreadId, ThreadStatus};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Notification, NotificationOptions, NotificationPermission};

/// What to say about a thread whose status changed, if anything.
fn news(before: Option<ThreadStatus>, thread: &Thread) -> Option<&'static str> {
    let now = thread.status;
    if before? == now || thread.archived_at.is_some() {
        return None;
    }
    match now {
        ThreadStatus::NeedsApproval => Some("Wants your approval"),
        ThreadStatus::NeedsAnswer => Some("Asks you a question"),
        ThreadStatus::Failed => Some("Failed"),
        // Stopping before it began is not worth an interruption.
        ThreadStatus::Idle if before != Some(ThreadStatus::Starting) => Some("Finished"),
        _ => None,
    }
}

/// Asks the browser for permission. Must come from a click. False when it was refused,
/// or when the page is not on HTTPS or localhost, where browsers have no notifications.
pub async fn ask_permission() -> bool {
    let supported = js_sys::Reflect::has(&window(), &"Notification".into()).unwrap_or(false);
    if !supported {
        return false;
    }
    let Ok(asked) = Notification::request_permission() else {
        return false;
    };
    let _ = JsFuture::from(asked).await;
    Notification::permission() == NotificationPermission::Granted
}

/// Watches every thread and notifies when the preference is on.
pub fn follow(app: App) {
    let enabled = app.prefs.memo(|prefs| prefs.notifications);
    Effect::new(move |before: Option<HashMap<ThreadId, ThreadStatus>>| {
        let threads = app.shell.threads.get();
        let mut now = HashMap::with_capacity(threads.len());
        for (id, thread) in threads {
            thread.with(|thread| {
                let before = before.as_ref().and_then(|before| before.get(&id).copied());
                if let Some(news) = news(before, thread)
                    && enabled.get_untracked()
                    && document().hidden()
                {
                    show(app, thread, news);
                }
                now.insert(id.clone(), thread.status);
            });
        }
        now
    });
}

fn show(app: App, thread: &Thread, body: &str) {
    let options = NotificationOptions::new();
    options.set_body(body);
    // A newer notification of the same thread replaces the previous one.
    options.set_tag(thread.id.as_str());
    options.set_icon("/icon.svg");
    let Ok(notification) = Notification::new_with_options(&thread.title, &options) else {
        return;
    };
    let id = thread.id.clone();
    let shown = notification.clone();
    let open = Closure::<dyn Fn()>::new(move || {
        let _ = window().focus();
        app.router.go(Route::Thread(id.clone()));
        shown.close();
    });
    notification.set_onclick(Some(open.into_js_value().unchecked_ref()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;

    #[test]
    fn only_changes_that_matter_are_news() {
        use ThreadStatus::*;
        let mut t = thread("a", "p");
        for (before, now, expected) in [
            (None, NeedsApproval, None),
            (Some(Running), Running, None),
            (Some(Running), NeedsApproval, Some("Wants your approval")),
            (Some(Running), NeedsAnswer, Some("Asks you a question")),
            (Some(NeedsAnswer), Running, None),
            (Some(Running), Idle, Some("Finished")),
            (Some(Starting), Idle, None),
            (Some(Running), Failed, Some("Failed")),
        ] {
            t.status = now;
            assert_eq!(news(before, &t), expected, "{before:?} to {now:?}");
        }
        t.archived_at = Some(1);
        assert_eq!(news(Some(Running), &t), None);
    }
}
