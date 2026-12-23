//! Starting a thread. Styles: `styles/composer.css`.

use crate::app::use_app;
use crate::layout::TopBar;
use crate::router::Route;
use crate::ui::{Button, Kind, Overlay, Select, SelectOption};
use leptos::prelude::*;
use rustycrew_proto::rpc::ThreadCreate;
use rustycrew_proto::{MessageInput, ProjectId, WorkspaceKind};

/// The start screen.
#[component]
pub fn NewThread(
    /// Preselected by the address. `None` means the last one used, `Prefs::last_project`.
    project_id: Option<ProjectId>,
) -> impl IntoView {
    let app = use_app();
    let last = app.prefs.with_untracked(|p| p.last_project.clone());
    let chosen = RwSignal::new(project_id.or(last));
    let project = Memo::new(move |_| {
        chosen
            .get()
            .and_then(|id| app.shell.project(&id))
            .or_else(|| app.shell.projects.with(|list| list.first().cloned()))
    });
    let text = RwSignal::new(String::new());
    let options = Signal::derive(move || {
        app.shell.projects.with(|list| {
            list.iter()
                .map(|p| SelectOption::new(p.id.as_str(), &p.name))
                .collect::<Vec<_>>()
        })
    });
    let start = move || {
        let Some(project) = project.get_untracked() else {
            return;
        };
        let settings = app.shell.settings.get_untracked();
        let message = MessageInput {
            text: text.get_untracked(),
            ..MessageInput::default()
        };
        if message.is_empty() {
            return;
        }
        app.prefs
            .update(|p| p.last_project = Some(project.id.clone()));
        let call = ThreadCreate {
            project_id: project.id,
            config: project.default_config.unwrap_or(settings.default_config),
            workspace: project
                .default_workspace
                .filter(|_| project.is_git)
                .unwrap_or(WorkspaceKind::Local),
            base_branch: None,
            message: Some(message),
        };
        app.run_then(call, move |thread| {
            app.shell.put_thread(thread.clone());
            app.router.go(Route::Thread(thread.id));
        });
    };
    view! {
        <TopBar title="New thread"/>
        <div class="empty new-thread">
            {move || if project.get().is_none() {
                view! {
                    <p>"Add a project first: a folder on the server where agents work."</p>
                    <Button kind=Kind::Primary on:click=move |_| app.ui.show(Overlay::AddProject)>
                        "Add a project"
                    </Button>
                }.into_any()
            } else {
                view! {
                    <Select
                        label="Project" options
                        value=Signal::derive(move || project.get().map(|p| p.id.into_string()).unwrap_or_default())
                        on_change=move |id: String| chosen.set(Some(id.into()))
                    />
                    <textarea
                        class="input" rows="6" dir="auto" data-keys="composer" aria-label="First message"
                        placeholder="Describe the work" bind:value=text
                    ></textarea>
                    <Button kind=Kind::Primary on:click=move |_| start()>"Start thread"</Button>
                }.into_any()
            }}
        </div>
    }
}
