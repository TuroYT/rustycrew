//! One function per [`Call`], grouped by subject.

pub(crate) mod accounts;
mod addresses;
mod agent_setup;
mod agent_tools;
mod browse;
pub(crate) mod drafts;
mod editors;
pub mod files;
mod git;
mod gitwork;
mod grep;
mod import;
mod mcp_servers;
pub mod operations;
pub mod paths;
pub(crate) mod projects;
mod pulls;
mod scan;
mod search;
mod sessions;
pub(crate) mod settings;
mod skills;
mod threads;
pub(crate) mod trust;
mod wake;
mod watch;
pub(crate) mod workspace;
mod workspace_files;

#[cfg(test)]
pub(crate) mod harness;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod workspace_tests;

pub(crate) use projects::has_repository;
pub use watch::watch_pull_requests;
pub(crate) use workspace::is_pending;

use crate::{Shared, hub::ClientId, util::internal};
use rustycrew_git::GitError;
use rustycrew_proto::{rpc::*, *};
use serde::Serialize;
use serde_json::Value;

pub(crate) type Reply<T> = Result<T, RpcError>;

pub(crate) fn invalid(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Invalid, message)
}

pub(crate) fn conflict(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Conflict, message)
}

pub(crate) fn not_found(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::NotFound, message)
}

/// What git said, for the person who asked: a refusal about their input is `Invalid`,
/// anything else is an outside program that failed.
pub(crate) fn git_error(error: GitError) -> RpcError {
    match error {
        GitError::Invalid(message) => invalid(message),
        error => RpcError::new(ErrorCode::External, error.to_string()),
    }
}

pub(crate) const NO_THREAD: &str = "This thread no longer exists.";
pub(crate) const NO_PROJECT: &str = "This project no longer exists.";

/// The thread a call is about, or the answer that it is gone.
pub(crate) async fn existing_thread(app: &Shared, id: &ThreadId) -> Reply<Thread> {
    let found = app.store.thread(id).await.map_err(internal)?;
    found.ok_or_else(|| not_found(NO_THREAD))
}

/// The project a call is about, or the answer that it is gone.
pub(crate) async fn existing_project(app: &Shared, id: &ProjectId) -> Reply<Project> {
    let found = app.store.project(id).await.map_err(internal)?;
    found.ok_or_else(|| not_found(NO_PROJECT))
}

fn done<T: Serialize>(result: Reply<T>) -> Reply<Value> {
    result.and_then(|value| serde_json::to_value(value).map_err(internal))
}

/// Runs a call and encodes its reply. Read-only devices were already checked.
///
/// `SettingsSave` applies the changes to what the client sees of the settings and replies with
/// `Settings::for_client(device.access)`: replies are not filtered later.
pub async fn dispatch(app: &Shared, client: ClientId, device: &Device, call: Call) -> Reply<Value> {
    watch::seen(client);
    match call {
        Call::Ping(_) => done(Ok(())),

        Call::FoldersBrowse(call) => done(browse::folders(call).await),
        Call::FoldersUntrusted(call) => done(projects::untrusted(app, call).await),
        Call::ProjectAdd(call) => done(projects::add(app, call).await),
        Call::ProjectCreate(call) => done(projects::create(app, call).await),
        Call::ProjectClone(call) => done(projects::clone(app, call).await),
        Call::ProjectFromThread(call) => done(projects::from_thread(app, &call.thread_id).await),
        Call::ProjectScratch(_) => done(projects::scratch(app).await),
        Call::ProjectUpdate(call) => done(projects::update(app, call).await),
        Call::ProjectRemove(call) => done(projects::remove(app, call).await),
        Call::ProjectReorder(call) => done(projects::reorder(app, call).await),

        Call::ThreadCreate(call) => done(threads::create(app, call).await),
        Call::ThreadCreateBeside(call) => done(
            app.engine
                .create_beside(app, &call.worktree_of, call.config, call.message)
                .await,
        ),
        Call::ThreadUpdate(call) => done(wake::update(app, call).await),
        Call::ThreadVisit(call) => done(app.engine.visit(app, &call.id).await),
        Call::ThreadReorder(call) => done(app.engine.reorder(app, call).await),
        Call::ThreadRetitle(call) => done(app.engine.retitle(app, &call.id).await),
        Call::ThreadMove(call) => done(
            app.engine
                .move_thread(app, &call.id, &call.project_id)
                .await,
        ),
        Call::ThreadDelete(call) => done(threads::delete(app, call).await),
        Call::ThreadFork(call) => done(app.engine.fork(app, &call.id, &call.turn_id).await),
        Call::ThreadSide(call) => done(app.engine.side(app, &call.id, call.message).await),
        Call::ThreadsArchived(_) => done(threads::archived(app).await),
        Call::ThreadsSearch(call) => done(threads::search(app, call).await),
        Call::ThreadSubscribe(call) => done(app.engine.view(app, &call.id, Some(client)).await),
        Call::ThreadUnsubscribe(call) => {
            app.hub.unsubscribe(client, &call.id);
            done(Ok(()))
        }
        Call::ItemsBefore(call) => done(threads::items_before(app, call).await),

        Call::MessageSend(call) => done(
            app.engine
                .send(
                    app,
                    &call.thread_id,
                    &call.client_key,
                    call.message,
                    call.delivery,
                )
                .await,
        ),
        Call::TurnInterrupt(call) => done(app.engine.interrupt(app, &call.thread_id).await),
        Call::RequestRespond(call) => done(
            app.engine
                .respond(app, &call.thread_id, &call.request_id, call.answer)
                .await,
        ),
        Call::SecretKeep(call) => done(threads::keep_secret(app, call).await),
        Call::QueueEdit(call) => done(
            app.engine
                .queue_edit(app, &call.thread_id, &call.id, call.message)
                .await,
        ),
        Call::QueueMove(call) => done(
            app.engine
                .queue_move(app, &call.thread_id, &call.id, call.before)
                .await,
        ),
        Call::QueueRemove(call) => done(
            app.engine
                .queue_remove(app, &call.thread_id, &call.id)
                .await,
        ),
        Call::QueueSendNow(call) => done(
            app.engine
                .queue_send_now(app, &call.thread_id, &call.id)
                .await,
        ),
        Call::QueueResume(call) => done(app.engine.queue_resume(app, &call.thread_id).await),
        Call::ResumeNow(call) => done(app.engine.resume_now(app, &call.thread_id).await),
        Call::ResumeCancel(call) => done(app.engine.resume_cancel(app, &call.thread_id).await),
        Call::ThreadRevert(call) => done(
            app.engine
                .revert(app, &call.thread_id, &call.turn_id, call.restore_files)
                .await,
        ),
        Call::SessionRestart(call) => done(app.engine.restart_session(app, &call.thread_id).await),

        Call::CrewWorkGet(call) => done(app.engine.crew_work(app, call).await),
        Call::CrewStop(call) => done(app.engine.crew_stop(app, &call.thread_id, call.id).await),

        Call::GitStatusGet(call) => done(git::status(app, call).await),
        Call::GitDiffGet(call) => done(git::diff(app, device.access, call).await),
        Call::GitTotals(call) => done(git::totals(app, device.access, call).await),
        Call::GitFileLines(call) => done(git::file_lines(app, call).await),
        Call::GitCommits(call) => done(git::commits(app, device.access, call).await),
        Call::GitBranches(call) => done(git::branches(app, call).await),
        Call::GitSwitch(call) => done(gitwork::switch(app, call).await),
        Call::GitDraftMessage(call) => done(gitwork::draft_message(app, call).await),
        Call::GitCommit(call) => done(gitwork::commit(app, call).await),
        Call::GitPush(call) => done(gitwork::push(app, call).await),
        Call::GitPull(call) => done(gitwork::pull(app, call).await),
        Call::GitDiscard(call) => done(gitwork::discard(app, call).await),
        Call::PrDraft(call) => done(gitwork::draft_pull_request(app, call).await),
        Call::PrCreate(call) => done(gitwork::create_pull_request(app, call).await),
        Call::PrRefresh(call) => done(gitwork::refresh_pull_request(app, call).await),
        Call::PrDetailGet(call) => done(git::pull_request_detail(app, device.access, call).await),
        Call::PrSearch(call) => done(git::pull_request_search(app, call).await),
        Call::PrMerge(call) => done(pulls::merge(app, call).await),
        Call::PrCommentAdd(call) => done(pulls::comment(app, call).await),
        Call::PrReviewAdd(call) => done(pulls::review(app, call).await),
        Call::PrCheckout(call) => done(pulls::checkout(app, call).await),
        Call::PrThread(call) => done(
            app.engine
                .create_for_pull_request(app, &call.project_id, call.number)
                .await,
        ),
        Call::GitCancel(call) => done(gitwork::cancel(app, call).await),

        Call::FilesList(call) => done(workspace_files::list(app, call).await),
        Call::FilesSearch(call) => done(search::files(app, call).await),
        Call::FilesResolve(call) => done(search::resolve(app, call).await),
        Call::FileRead(call) => done(workspace_files::read(app, call).await),
        Call::FileMedia(call) => done(workspace_files::media(app, call).await),
        Call::PdfInfo(call) => done(workspace_files::pdf(app, call).await),
        Call::FileWrite(call) => done(workspace_files::write(app, call).await),
        Call::FilesGrep(call) => done(grep::grep(app, call).await),
        Call::EditorsList(_) => done(Ok(editors::list(app, client))),
        Call::EditorOpen(call) => done(editors::open(app, client, call).await),
        Call::SkillsList(call) => done(skills::list(app, call).await),
        Call::SourceToolsGet(_) => done(Ok(rustycrew_git::tools().await)),
        Call::ProjectsScan(_) => done(scan::scan(app).await),
        Call::SessionsList(_) => done(sessions::list(app).await),
        Call::SessionImport(call) => done(sessions::import(app, call).await),

        Call::TerminalOpen(call) => done(app.terminals.open(app, call).await),
        Call::TerminalAttach(call) => done(app.terminals.attach(app, client, &call.id)),
        Call::TerminalDetach(call) => {
            app.terminals.detach(client, &call.id);
            done(Ok(()))
        }
        Call::TerminalInput(call) => done(app.terminals.input(&call.id, &call.data)),
        Call::TerminalResize(call) => {
            done(app.terminals.resize(app, &call.id, call.cols, call.rows))
        }
        Call::TerminalClose(call) => done(app.terminals.close(app, &call.id)),

        Call::AwakeGet(_) => done(Ok(app.awake.get())),
        Call::UpdateGet(_) => done(Ok(app.updates.get(app).await)),
        Call::UpdateCheck(_) => done(app.updates.check(app).await),
        Call::BrowserHostGet(_) => done(app.browser.host(app).await),
        Call::DevServersList(call) => done(app.browser.servers(app, &call.thread_id).await),
        Call::BrowserOpen(call) => done(app.browser.open(app, call).await),
        Call::BrowserClose(call) => done(app.browser.close(app, &call.id)),
        Call::BrowserGo(call) => done(app.browser.go(app, call).await),
        Call::BrowserWatch(call) => done(app.browser.watched(app, client, call).await),
        Call::BrowserUnwatch(call) => {
            app.browser.unwatch(client, &call.id);
            done(Ok(()))
        }
        Call::BrowserSeen(call) => {
            app.browser.seen(app, client, &call.id, call.number);
            done(Ok(()))
        }
        Call::BrowserInput(call) => done(app.browser.input(app, client, call).await),
        Call::BrowserLookSet(call) => done(app.browser.set_look(app, &call)),
        Call::BrowserHold(call) => done(app.browser.hold(app, &call)),
        Call::BrowserDialogAnswer(call) => done(app.browser.answer(app, call)),
        Call::BrowserMenuPick(call) => done(app.browser.pick(app, call).await),
        Call::BrowserNoticeDismiss(call) => done(app.browser.dismiss(app, &call.id)),
        Call::BrowserPicture(call) => done(app.browser.picture(app, call).await),
        Call::BrowserCopy(call) => done(app.browser.copy(app, call).await),
        Call::BrowserElementAt(call) => done(app.browser.element(app, call).await),

        Call::ScheduleSave(call) => done(crate::scheduler::save(app, call.id, call.spec).await),
        Call::ScheduleDelete(call) => done(crate::scheduler::delete(app, &call.id).await),
        Call::ScheduleRunNow(call) => done(crate::scheduler::run_now(app, &call.id).await),

        Call::SettingsSave(call) => done(settings::save(app, device, &call.changes).await),
        Call::ImportFind(_) => done(Ok(import::find(app, client, device))),
        Call::ImportPreview(call) => done(import::preview(app, client, device, call).await),
        Call::ImportApply(call) => done(import::apply(app, client, device, call).await),
        Call::AgentSetupGet(call) => done(agent_setup::get(app, client, &call.agent).await),
        Call::AgentToolsGet(call) => done(agent_tools::get(app, call).await),
        Call::AgentSetupRun(call) => done(agent_setup::run(app, client, call).await),
        Call::AgentsRefresh(_) => done(Ok(app.catalog.refresh(app).await)),
        Call::UsageGet(call) => done(settings::usage(app, call).await),
        Call::UsageResets(call) => done(crate::resets::list(app, &call.agent).await),
        Call::UsageReset(call) => done(crate::resets::consume(app, &call.agent, call.credit).await),
        Call::DevicesList(_) => done(settings::devices(app, device).await),
        Call::DevicesStatus(_) => done(settings::devices_status(app).await),
        Call::DeviceRevoke(call) => done(crate::auth::Auth::revoke(app, &call.id).await),
        Call::PairingCreate(call) => {
            let creator = Some(&device.id);
            done(crate::auth::Auth::create_pairing(app, &call.origin, call.access, creator).await)
        }
        Call::ServerAddresses(_) => done(addresses::list(app)),

        Call::DictationKeySave(call) => done(crate::dictation::save_key(app, &call.key)),
        Call::DictationModelsList(_) => done(crate::dictation::models(app).await),
        Call::DictationStart(call) => {
            done(crate::dictation::start(app, client, device, call.id).await)
        }
        Call::DictationAudio(call) => done(app.dictation.audio(client, &call.id, &call.data)),
        Call::DictationStop(call) => done(app.dictation.stop(client, &call.id)),
        Call::DictationCancel(call) => {
            app.dictation.cancel(client, &call.id);
            done(Ok(()))
        }

        Call::ConnectStatusGet(_) => done(Ok(app.connect.status())),
        Call::ConnectStart(call) => done(crate::connect::start(app, &call.url).await),
        Call::ConnectAnswer(call) => done(app.connect.answer(&call.code, call.accept)),
        Call::ConnectUnlink(_) => done(crate::connect::unlink(app).await),
        Call::ConnectBrowsers(call) => done(crate::connect::set_browsers(app, call.rule).await),
    }
}
