//! Saving one setting at a time, without undoing what other clients or earlier saves did.
//!
//! Only what changed is sent, compared with the newest copy at the moment it is sent, never
//! with the one the screen was opened with. Saves go
//! out one after the other, each starting from what the previous one returned, because
//! the server's own broadcast of that result may not have arrived yet.

use crate::app::App;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::SettingsSave;
use rustycrew_proto::{RpcError, Settings, SettingsPatch};
use std::collections::VecDeque;
use std::time::Duration;

/// Where a save stands, shown next to the field it belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Saving,
    Saved,
    Failed(String),
}

/// Checks and applies one change. An error stops the save and is shown as it is.
pub type Change = Box<dyn FnOnce(&mut Settings) -> Result<(), String>>;

struct Job {
    change: Change,
    status: RwSignal<Status>,
    saved: Box<dyn FnOnce()>,
}

#[derive(Clone, Copy)]
pub struct Saver {
    app: App,
    queue: StoredValue<VecDeque<Job>, LocalStorage>,
    running: StoredValue<bool>,
    /// What the last save of a running series returned.
    basis: StoredValue<Option<Settings>, LocalStorage>,
}

pub fn use_saver() -> Saver {
    expect_context::<Saver>()
}

impl Saver {
    pub fn new(app: App) -> Self {
        Self {
            app,
            queue: StoredValue::new_local(VecDeque::new()),
            running: StoredValue::new(false),
            basis: StoredValue::new_local(None),
        }
    }

    /// Applies `change` to the newest settings and sends them. `saved` runs once the
    /// server accepted them.
    pub fn save(
        &self,
        status: RwSignal<Status>,
        change: impl FnOnce(&mut Settings) -> Result<(), String> + 'static,
        saved: impl FnOnce() + 'static,
    ) {
        let job = Job {
            change: Box::new(change),
            status,
            saved: Box::new(saved),
        };
        self.queue.update_value(|queue| queue.push_back(job));
        if !self.running.get_value() {
            self.next();
        }
    }

    /// Saves a change with nothing to do afterwards.
    pub fn apply(&self, status: RwSignal<Status>, change: impl FnOnce(&mut Settings) + 'static) {
        self.save(
            status,
            move |settings| {
                change(settings);
                Ok(())
            },
            || {},
        );
    }

    fn next(self) {
        let Some(job) = self
            .queue
            .try_update_value(|queue| queue.pop_front())
            .flatten()
        else {
            self.running.set_value(false);
            self.basis.set_value(None);
            return;
        };
        self.running.set_value(true);
        let Job {
            change,
            status,
            saved,
        } = job;
        let base = self
            .basis
            .get_value()
            .unwrap_or_else(|| self.app.shell.settings.get_untracked());
        let mut settings = base.clone();
        if let Err(message) = change(&mut settings) {
            let _ = status.try_set(Status::Failed(message));
            return self.carry_on(Some(base));
        }
        let changes = match SettingsPatch::between(&base, &settings) {
            Ok(changes) => changes,
            Err(error) => {
                let _ = status.try_set(Status::Failed(error.message));
                return self.carry_on(Some(base));
            }
        };
        if changes.is_empty() {
            let _ = status.try_set(Status::Saved);
            saved();
            return self.carry_on(Some(base));
        }
        let _ = status.try_set(Status::Saving);
        self.app
            .net
            .call_then(SettingsSave { changes }, move |reply| match reply {
                Ok(stored) => {
                    let _ = status.try_set(Status::Saved);
                    saved();
                    self.carry_on(Some(stored));
                }
                Err(error) => {
                    let _ = status.try_set(Status::Failed(error.message));
                    self.carry_on(Some(base));
                }
            });
    }

    fn carry_on(self, basis: Option<Settings>) {
        self.basis.set_value(basis);
        self.next();
    }
}

/// Saves one change from outside the settings screens. Sent at once, awaited or not.
pub fn change_settings(
    app: App,
    change: impl FnOnce(&mut Settings),
) -> impl Future<Output = Result<Settings, RpcError>> + 'static {
    let old = app.shell.settings.get_untracked();
    let mut new = old.clone();
    change(&mut new);
    let reply =
        SettingsPatch::between(&old, &new).map(|changes| app.net.call(SettingsSave { changes }));
    async move { reply?.await }
}

/// How long "Saved" stays on screen.
const SAVED_FOR: Duration = Duration::from_millis(2500);

/// The outcome of a save, announced to screen readers.
#[component]
pub fn Note(status: RwSignal<Status>) -> impl IntoView {
    Effect::new(move || {
        if status.get() == Status::Saved {
            set_timeout(
                move || {
                    if status.try_get_untracked() == Some(Status::Saved) {
                        let _ = status.try_set(Status::Idle);
                    }
                },
                SAVED_FOR,
            );
        }
    });
    view! {
        <span class="save-status" role="status">
            {move || match status.get() {
                Status::Idle => None,
                Status::Saving => Some(view! { <span>{t!("Saving", "Enregistrement")}</span> }.into_any()),
                Status::Saved => Some(view! { <span class="save-ok">{t!("Saved", "Enregistré")}</span> }.into_any()),
                Status::Failed(message) => {
                    Some(view! { <span class="save-failed" role="alert">{message}</span> }.into_any())
                }
            }}
        </span>
    }
}
