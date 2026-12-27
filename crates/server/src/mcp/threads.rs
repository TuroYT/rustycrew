//! The tools about threads: look around, start and hand over work, steer and stop.

use super::{
    Ctx, ToolError, ToolResult,
    args::Args,
    delegate::{self, DEFAULT_WAIT, MAX_WAIT},
    rules,
};
use crate::{
    Shared,
    engine::NewThread,
    util::{first_chars, internal, new_id},
};
use rustycrew_proto::{rpc::Delivery, *};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};
use tokio::sync::Mutex;

const DEFAULT_LIST: u64 = 30;
const MAX_LIST: u64 = 100;
const DEFAULT_READ: u64 = 20;
const MAX_READ: u64 = 50;
const DEFAULT_ITEM_CHARS: u64 = 4_000;
const MAX_ITEM_CHARS: u64 = 20_000;
/// Models listed per agent in the overview.
const OVERVIEW_MODELS: usize = 25;

/// Counting the children of a thread and adding one must not interleave.
static STARTING: Mutex<()> = Mutex::const_new(());

pub async fn overview(ctx: &Ctx) -> ToolResult {
    let app = &ctx.app;
    let projects = app.store.projects().await.map_err(internal)?;
    let all = app.store.threads(false).await.map_err(internal)?;
    let by_id: HashMap<&ThreadId, &Thread> =
        all.iter().map(|thread| (&thread.id, thread)).collect();
    let me = &ctx.me;
    let projects: Vec<Value> = projects
        .iter()
        .map(|p| {
            json!({
                "id": p.id, "name": p.name, "path": p.path,
                "git": p.is_git, "default_branch": p.default_branch, "missing": p.missing,
            })
        })
        .collect();
    let agents: Vec<Value> = app.catalog.list().iter().map(agent_summary).collect();
    Ok(json!({
        "me": {
            "thread_id": me.id,
            "title": me.title,
            "project_id": me.project_id,
            "status": me.status,
            "agent": me.config.agent,
            "model": me.config.model,
            "effort": me.config.effort,
            "mode": me.config.mode,
            "workspace": {
                "kind": me.workspace.kind,
                "path": me.workspace.path,
                "branch": me.workspace.branch,
            },
            "delegation_depth": rules::depth(me, &by_id),
            "live_children": rules::live_children(&all, &me.id),
        },
        "limits": {
            "max_delegation_depth": rules::MAX_DEPTH,
            "max_live_children": rules::MAX_LIVE_CHILDREN,
            "max_wait_seconds": MAX_WAIT.as_secs(),
            "modes_from_careful_to_free": PermissionMode::ALL,
        },
        "projects": projects,
        "agents": agents,
    }))
}

fn agent_summary(agent: &AgentInfo) -> Value {
    let models: Vec<Value> = agent
        .models
        .iter()
        .take(OVERVIEW_MODELS)
        .map(|model| json!({"id": model.id, "name": model.name, "efforts": model.efforts}))
        .collect();
    json!({
        "id": agent.id,
        "name": agent.name,
        "status": agent.status,
        "default_model": agent.default_model,
        "models": models,
        "models_total": agent.models.len(),
        "modes": agent.capabilities.modes,
        "can_plan": agent.capabilities.plan,
        "can_steer": agent.capabilities.steer,
    })
}

pub async fn list(ctx: &Ctx, args: &Args) -> ToolResult {
    let app = &ctx.app;
    let limit = args
        .uint("limit")?
        .unwrap_or(DEFAULT_LIST)
        .clamp(1, MAX_LIST) as usize;
    let offset = args.uint("offset")?.unwrap_or(0) as usize;
    let status = args.text("status")?;
    let query = args.text("query")?.map(|query| query.to_lowercase());
    let project = args.text("project_id")?;
    let children_of = match args.text("children_of")?.as_deref() {
        Some("me") => Some(ctx.me.id.to_string()),
        other => other.map(str::to_owned),
    };
    let archived = args.flag("archived")?.unwrap_or(false);
    let wanted_status = match status.as_deref() {
        None | Some("any") => None,
        Some(status) => Some(
            named::<ThreadStatus>(status)
                .ok_or_else(|| ToolError::new(format!("“{status}” is not a status. Use idle, starting, running, needs_approval, needs_answer or failed.")))?,
        ),
    };
    let threads = app.store.threads(archived).await.map_err(internal)?;
    let found: Vec<&Thread> = threads
        .iter()
        .filter(|thread| wanted_status.is_none_or(|status| thread.status == status))
        .filter(|thread| {
            project
                .as_ref()
                .is_none_or(|id| thread.project_id.as_str() == id)
        })
        .filter(|thread| {
            query.as_ref().is_none_or(|query| {
                thread.title.to_lowercase().contains(query)
                    || thread
                        .workspace
                        .branch
                        .as_ref()
                        .is_some_and(|b| b.to_lowercase().contains(query))
            })
        })
        .filter(|thread| {
            children_of
                .as_ref()
                .is_none_or(|parent| rules::is_child_of(thread, &ThreadId::new(parent.clone())))
        })
        .collect();
    let page: Vec<Value> = found
        .iter()
        .skip(offset)
        .take(limit)
        .map(|thread| thread_summary(thread))
        .collect();
    let next = (offset + page.len() < found.len()).then_some(offset + page.len());
    Ok(json!({ "threads": page, "total": found.len(), "next_offset": next }))
}

fn thread_summary(thread: &Thread) -> Value {
    let parent = thread
        .origin
        .as_ref()
        .filter(|origin| origin.kind == OriginKind::Delegate)
        .and_then(|origin| origin.thread_id.clone());
    json!({
        "thread_id": thread.id,
        "title": thread.title,
        "status": thread.status,
        "project_id": thread.project_id,
        "agent": thread.config.agent,
        "model": thread.config.model,
        "mode": thread.config.mode,
        "branch": thread.workspace.branch,
        "last_activity_at": thread.last_activity_at,
        "archived": thread.archived_at.is_some(),
        "started_by_thread": parent,
        "pull_request": thread.pull_request.as_ref().map(|pr| json!({"number": pr.number, "url": pr.url, "state": pr.state})),
    })
}

pub async fn read(ctx: &Ctx, args: &Args) -> ToolResult {
    let app = &ctx.app;
    let id = ThreadId::new(args.required_text("thread_id")?);
    let Some(thread) = app.store.thread(&id).await.map_err(internal)? else {
        return Err(ToolError::new("This thread does not exist."));
    };
    let max_chars = args
        .uint("max_chars")?
        .unwrap_or(DEFAULT_ITEM_CHARS)
        .clamp(200, MAX_ITEM_CHARS) as usize;
    if let Some(ordinal) = args.int("item")? {
        let offset = args.uint("offset")?.unwrap_or(0) as usize;
        return read_item(app, &thread, ordinal, offset, max_chars).await;
    }
    let limit = args
        .uint("limit")?
        .unwrap_or(DEFAULT_READ)
        .clamp(1, MAX_READ) as u32;
    let everything = match args.text("view")?.as_deref() {
        None | Some("messages") => false,
        Some("all") => true,
        Some(other) => {
            return Err(ToolError::new(format!(
                "“view” is “messages” or “all”, not “{other}”."
            )));
        }
    };
    let before = args.int("before")?;
    // Tool and reasoning rows crowd out the messages: read more rows to fill a page.
    let wanted = if everything {
        limit
    } else {
        limit.saturating_mul(4).min(MAX_READ as u32 * 4)
    };
    let (items, has_older) = app
        .store
        .items_before(&id, before, wanted)
        .await
        .map_err(internal)?;
    let mut shown: Vec<Value> = Vec::new();
    let mut oldest = None;
    for item in items.iter().rev() {
        if shown.len() >= limit as usize {
            break;
        }
        oldest = Some(item.ordinal);
        if let Some(row) = describe(item, everything, max_chars) {
            shown.push(row);
        }
    }
    shown.reverse();
    // More rows exist below the one read last, whether or not they were shown.
    let has_older = has_older
        || items
            .iter()
            .any(|item| oldest.is_some_and(|at| item.ordinal < at));
    let requests = app.store.requests(&id).await.map_err(internal)?;
    Ok(json!({
        "thread_id": thread.id,
        "title": thread.title,
        "status": thread.status,
        "waiting_for_a_person": requests.len(),
        "items": shown,
        "has_older": has_older,
        "next_before": if has_older { oldest.map(Value::from) } else { None },
    }))
}

/// One item, a page of its text at a time.
async fn read_item(
    app: &Shared,
    thread: &Thread,
    ordinal: i64,
    offset: usize,
    max_chars: usize,
) -> ToolResult {
    let (found, _) = app
        .store
        .items_before(&thread.id, Some(ordinal.saturating_add(1)), 1)
        .await
        .map_err(internal)?;
    let Some(item) = found.into_iter().find(|item| item.ordinal == ordinal) else {
        return Err(ToolError::new(format!(
            "This thread has no item {ordinal}."
        )));
    };
    let (kind, text) = full_text(&item.body);
    let total = text.chars().count();
    let page: String = text.chars().skip(offset).take(max_chars).collect();
    let end = offset + page.chars().count();
    Ok(json!({
        "thread_id": thread.id,
        "ordinal": item.ordinal,
        "kind": kind,
        "text": page,
        "offset": offset,
        "total_chars": total,
        "next_offset": (end < total).then_some(end),
    }))
}

fn full_text(body: &ItemBody) -> (&'static str, String) {
    match body {
        ItemBody::User { text, .. } => ("user", text.clone()),
        ItemBody::Assistant { text, .. } => ("assistant", text.clone()),
        ItemBody::Reasoning { text, .. } => ("reasoning", text.clone()),
        ItemBody::Tool(call) => ("tool", format!("{}\n{}", call.title, call.output)),
        ItemBody::Todo { steps } => ("todo", steps_text(steps)),
        ItemBody::Plan { markdown } => ("plan", markdown.clone()),
        ItemBody::Notice { text, .. } => ("notice", text.clone()),
        ItemBody::Answered { questions, answers } => ("answers", answers_text(questions, answers)),
        ItemBody::Compacted { state, reason, .. } => ("compacted", compacted_text(*state, reason)),
        ItemBody::Setup { steps, output } => ("setup", setup_text(steps, output)),
        ItemBody::Unknown => ("unknown", String::new()),
    }
}

fn answers_text(questions: &[Question], answers: &BTreeMap<String, Vec<String>>) -> String {
    let lines: Vec<String> = questions
        .iter()
        .map(|question| match answers.get(&question.id) {
            Some(chosen) if !chosen.is_empty() => {
                format!("{}\n{}", question.text, chosen.join(", "))
            }
            _ => format!("{}\n(not answered)", question.text),
        })
        .collect();
    lines.join("\n\n")
}

fn compacted_text(state: CompactState, reason: &Option<String>) -> String {
    match state {
        CompactState::Running => "Earlier messages are being summarized.".into(),
        CompactState::Done => "Earlier messages were summarized.".into(),
        CompactState::Stopped => "Summarizing earlier messages was stopped.".into(),
        CompactState::Unknown => "Earlier messages, summarized or not.".into(),
        CompactState::Failed => match reason {
            Some(reason) => format!("Earlier messages could not be summarized: {reason}"),
            None => "Earlier messages could not be summarized.".into(),
        },
    }
}

fn setup_text(steps: &[SetupStep], output: &str) -> String {
    let state = |state| match state {
        SetupState::Pending => "to do",
        SetupState::Running => "running",
        SetupState::Done => "done",
        SetupState::Failed => "failed",
        SetupState::Skipped => "skipped",
        SetupState::Unknown => "unknown",
    };
    let mut text = String::new();
    for step in steps {
        text.push_str(&format!("{}: {}\n", step.label, state(step.state)));
    }
    text + output
}

fn steps_text(steps: &[PlanStep]) -> String {
    let mark = |status: StepStatus| match status {
        StepStatus::Done => "[x]",
        StepStatus::Active => "[~]",
        StepStatus::Pending => "[ ]",
    };
    let lines: Vec<String> = steps
        .iter()
        .map(|step| format!("{} {}", mark(step.status), step.text))
        .collect();
    lines.join("\n")
}

/// A row for a page. Messages only unless `everything`.
fn describe(item: &Item, everything: bool, max_chars: usize) -> Option<Value> {
    let (kind, text) = match &item.body {
        ItemBody::User { .. }
        | ItemBody::Assistant { .. }
        | ItemBody::Plan { .. }
        | ItemBody::Notice { .. }
        | ItemBody::Answered { .. }
        | ItemBody::Compacted { .. } => full_text(&item.body),
        _ if !everything => return None,
        other => full_text(other),
    };
    let (shown, truncated) = delegate::bounded(&text, max_chars);
    let mut row = json!({
        "ordinal": item.ordinal,
        "kind": kind,
        "text": shown,
        "truncated": truncated,
    });
    if truncated && let Some(fields) = row.as_object_mut() {
        fields.insert("total_chars".into(), json!(text.chars().count()));
    }
    if let (ItemBody::Tool(call), Some(fields)) = (&item.body, row.as_object_mut()) {
        fields.insert("tool".into(), json!(call.name));
        fields.insert("tool_status".into(), json!(call.status));
        fields.insert("exit_code".into(), json!(call.exit_code));
    }
    Some(row)
}

/// A new thread below this one. `delegated` threads also owe their answer to this one.
async fn spawn(
    ctx: &Ctx,
    args: &Args,
    prompt: Option<String>,
    delegated: bool,
) -> Result<Thread, ToolError> {
    let app = &ctx.app;
    let _alone = STARTING.lock().await;
    let all = app.store.threads(false).await.map_err(internal)?;
    // Its state now, not the one from the start of the call.
    let me = all
        .iter()
        .find(|thread| thread.id == ctx.me.id)
        .unwrap_or(&ctx.me);
    rules::may_start_child(me, &all)?;
    let config = child_config(&ctx.me.config, args)?;
    let worktree = match args.text("isolation")?.as_deref() {
        None | Some("shared") => args.flag("worktree")?.unwrap_or(false),
        Some("worktree") => true,
        Some(other) => {
            return Err(ToolError::new(format!(
                "“isolation” is “shared” or “worktree”, not “{other}”."
            )));
        }
    };
    let new = NewThread {
        project_id: args
            .text("project_id")?
            .map_or_else(|| ctx.me.project_id.clone(), ProjectId::new),
        config,
        workspace: if worktree {
            WorkspaceKind::Worktree
        } else {
            WorkspaceKind::Local
        },
        base_branch: args.text("base_branch")?,
        title: args.text("title")?,
        origin: Some(ThreadOrigin {
            kind: OriginKind::Delegate,
            thread_id: Some(ctx.me.id.clone()),
        }),
        message: prompt.map(|text| MessageInput {
            text,
            ..MessageInput::default()
        }),
    };
    let thread = app.engine.create(app, new).await?;
    if delegated {
        delegate::register(&thread.id, &ctx.me.id);
        delegate::watch(app, &thread.id);
    }
    Ok(thread)
}

/// The agent, model and effort of a new thread: those of this one unless asked otherwise.
pub fn child_config(own: &RunConfig, args: &Args) -> Result<RunConfig, ToolError> {
    let agent = args.text("agent")?.map(AgentId::new);
    let same_agent = agent.as_ref().is_none_or(|agent| *agent == own.agent);
    let wanted = match args.text("mode")? {
        Some(mode) => Some(parse_mode(&mode)?),
        None => None,
    };
    Ok(RunConfig {
        agent: agent.unwrap_or_else(|| own.agent.clone()),
        model: args
            .text("model")?
            .or_else(|| same_agent.then(|| own.model.clone()).flatten()),
        effort: args
            .text("effort")?
            .or_else(|| same_agent.then(|| own.effort.clone()).flatten()),
        mode: rules::mode_for(own.mode, wanted)?,
        plan: args.flag("plan")?.unwrap_or(false),
        options: if same_agent {
            own.options.clone()
        } else {
            Default::default()
        },
    }
    .for_another_thread())
}

/// The variant with this name, unless this version does not know it.
fn named<T: Serialize + DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_value(Value::String(name.to_owned()))
        .ok()
        .filter(version::is_known)
}

pub fn parse_mode(text: &str) -> Result<PermissionMode, ToolError> {
    named(text).ok_or_else(|| {
        ToolError::new(format!(
            "“{text}” is not a mode. Use supervised, accept_edits, auto or full_access."
        ))
    })
}

pub async fn start(ctx: &Ctx, args: &Args) -> ToolResult {
    let prompt = args.text("prompt")?;
    let thread = spawn(ctx, args, prompt, false).await?;
    Ok(json!({
        "thread_id": thread.id,
        "title": thread.title,
        "status": thread.status,
        "project_id": thread.project_id,
        "mode": thread.config.mode,
        "next": "It runs on its own. Use thread_wait to wait for it, or thread_read to see what it did.",
    }))
}

pub async fn delegate(ctx: &Ctx, args: &Args) -> ToolResult {
    let task = args.required_text_of(&["task", "prompt"])?;
    let thread = spawn(ctx, args, Some(task), true).await?;
    if !args.flag("wait")?.unwrap_or(false) {
        return Ok(delegate::report(&ctx.app, &thread, &ctx.me.id).await);
    }
    let timeout = wait_time(args, MAX_WAIT)?;
    finish_wait(ctx, &thread.id, timeout).await
}

pub async fn wait(ctx: &Ctx, args: &Args) -> ToolResult {
    let id = ThreadId::new(args.required_text("thread_id")?);
    if id == ctx.me.id {
        return Err(ToolError::new("A thread cannot wait for itself."));
    }
    let timeout = wait_time(args, DEFAULT_WAIT)?;
    finish_wait(ctx, &id, timeout).await
}

fn wait_time(args: &Args, default: Duration) -> Result<Duration, ToolError> {
    let asked = args.uint("timeout_seconds")?;
    Ok(asked
        .map_or(default, |seconds| Duration::from_secs(seconds.max(1)))
        .min(MAX_WAIT))
}

async fn finish_wait(ctx: &Ctx, id: &ThreadId, timeout: Duration) -> ToolResult {
    let thread = delegate::wait(&ctx.app, &ctx.me.id, id, timeout).await?;
    let mut report = delegate::report(&ctx.app, &thread, &ctx.me.id).await;
    if thread.status.is_busy()
        && !thread.status.needs_user()
        && let Some(fields) = report.as_object_mut()
    {
        fields.insert("timed_out".into(), json!(true));
    }
    Ok(report)
}

pub async fn send(ctx: &Ctx, args: &Args) -> ToolResult {
    let app = &ctx.app;
    let id = ThreadId::new(args.required_text("thread_id")?);
    let text = args.required_text_of(&["message", "text"])?;
    let delivery = match args.text("delivery")?.as_deref() {
        None | Some("queue") => Delivery::Queue,
        Some("steer") => Delivery::Steer,
        Some(other) => {
            return Err(ToolError::new(format!(
                "“delivery” is “queue” or “steer”, not “{other}”."
            )));
        }
    };
    if id == ctx.me.id {
        return Err(ToolError::new("A thread cannot send a message to itself."));
    }
    let target = steerable(app, ctx, &id).await?;
    if target.status.needs_user() {
        return Err(ToolError::new(
            "This thread is waiting for a person to answer a question or approve something. Only they can do that. Tell the user.",
        ));
    }
    let request = args
        .text("client_request_id")?
        .unwrap_or_else(|| new_id("req"));
    let key = format!("mcp:{}:{}", ctx.me.id, first_chars(&request, 200));
    let message = MessageInput {
        text,
        ..MessageInput::default()
    };
    app.engine.relay(app, &id, &key, message, delivery).await?;
    // A task handed over earlier is owed again when this message has been worked on.
    if delegate::parent_of(&id).as_ref() == Some(&ctx.me.id) {
        delegate::watch(app, &id);
    }
    let after = app.store.thread(&id).await.map_err(internal)?;
    Ok(json!({
        "thread_id": id,
        "sent": true,
        "status": after.map(|thread| thread.status),
    }))
}

pub async fn stop(ctx: &Ctx, args: &Args) -> ToolResult {
    let app = &ctx.app;
    let id = ThreadId::new(args.required_text("thread_id")?);
    if id == ctx.me.id {
        return Err(ToolError::new("A thread cannot stop itself."));
    }
    steerable(app, ctx, &id).await?;
    app.engine.interrupt(app, &id).await?;
    Ok(json!({ "thread_id": id, "stopped": true }))
}

/// A thread this one may message or stop.
pub async fn steerable(app: &Shared, ctx: &Ctx, id: &ThreadId) -> Result<Thread, ToolError> {
    let Some(target) = app.store.thread(id).await.map_err(internal)? else {
        return Err(ToolError::new("This thread does not exist."));
    };
    rules::may_act_on(ctx.me.config.mode, &target)?;
    Ok(target)
}
