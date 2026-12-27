//! Tells the user when a thread ends or needs them.

use crate::app::App;
use crate::router::Route;
use crate::ui::Toast;
use leptos::prelude::*;
use rustycrew_proto::{News, Thread, ThreadId, ThreadStatus};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Notification, NotificationOptions, NotificationPermission};

fn toast(news: News, title: &str) -> Toast {
    let toast = match news {
        News::Approval | News::Question | News::Stopped => Toast::warning(title),
        News::Failed => Toast::error(title),
        News::Finished | News::Unknown => Toast::success(title),
    };
    toast.text(news.text())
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

/// Watches every thread. The system is told while the page is hidden, and a toast says it
/// while the page shows another thread, each if the user wants it.
pub fn follow(app: App) {
    Effect::new(move |before: Option<HashMap<ThreadId, ThreadStatus>>| {
        let threads = app.shell.threads.get();
        let mut now = HashMap::with_capacity(threads.len());
        for (id, thread) in threads {
            thread.with(|thread| {
                let before = before.as_ref().and_then(|before| before.get(&id).copied());
                if let Some(news) = News::of(before, thread) {
                    tell(app, thread, news);
                }
                now.insert(id.clone(), thread.shown_status());
            });
        }
        now
    });
}

fn tell(app: App, thread: &Thread, news: News) {
    let (system, only_waiting, in_app) = app
        .prefs
        .with_untracked(|p| (p.notifications, p.notify_only_waiting, p.notify_in_app));
    if document().hidden() {
        if system && !(only_waiting && news == News::Finished) {
            show(app, thread, news.text());
        }
    } else if in_app && app.router.thread_untracked().as_ref() != Some(&thread.id) {
        let id = thread.id.clone();
        let open = move || app.router.go(Route::Thread(id.clone()));
        app.ui
            .toasts
            .show(toast(news, &thread.title).action("Open", open));
    }
}

fn show(app: App, thread: &Thread, body: &str) {
    let options = NotificationOptions::new();
    options.set_body(body);
    // A newer notification of the same thread replaces the previous one.
    options.set_tag(thread.id.as_str());
    options.set_icon(&crate::router::file("icon.svg"));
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
