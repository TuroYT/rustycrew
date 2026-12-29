//! A conversation as Markdown, to paste elsewhere.

use super::chat::Chat;
use super::message::lines_of;
use crate::ui::copy;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::ItemsBefore;
use rustycrew_proto::*;
use std::collections::BTreeMap;

const PAGE: u32 = 500;

/// Copies the whole conversation, after fetching what is not loaded.
pub fn copy_conversation(chat: Chat) {
    let app = chat.app;
    let title = chat
        .thread
        .get_untracked()
        .map(|thread| thread.title)
        .unwrap_or_default();
    let agent = untrack(|| chat.agent_name());
    let state = chat.state();
    let loaded: Vec<ItemBody> = state.rows.with_untracked(|rows| {
        rows.iter()
            .filter(|row| row.parent_id.is_none())
            .map(|row| with_text(row.body.get_untracked(), row.text.get_untracked()))
            .collect()
    });
    let first = state
        .rows
        .with_untracked(|rows| rows.first().map(|row| row.ordinal));
    let Some(ordinal) = first.filter(|_| state.has_older.get_untracked()) else {
        copy(
            app,
            markdown(&title, &agent, &loaded),
            t!("Conversation", "Conversation"),
        );
        return;
    };
    let id = chat.id();
    spawn_local(async move {
        match older(app, id, ordinal).await {
            Ok(mut items) => {
                items.extend(loaded);
                copy(
                    app,
                    markdown(&title, &agent, &items),
                    t!("Conversation", "Conversation"),
                );
            }
            Err(error) => app.ui.toasts.error(error.message),
        }
    });
}

/// Every item of the main agent before `ordinal`, oldest first.
async fn older(
    app: crate::app::App,
    id: ThreadId,
    mut ordinal: i64,
) -> Result<Vec<ItemBody>, RpcError> {
    let mut pages = Vec::new();
    loop {
        let page = app
            .net
            .call(ItemsBefore {
                thread_id: id.clone(),
                ordinal,
                limit: PAGE,
            })
            .await?;
        let first = page.items.first().map(|item| item.ordinal);
        let has_older = page.has_older;
        pages.push(page.items);
        match first {
            Some(first) if has_older && first < ordinal => ordinal = first,
            _ => break,
        }
    }
    let items = pages.into_iter().rev().flatten();
    Ok(items
        .filter(|item| item.parent_id.is_none())
        .map(|item| item.body)
        .collect())
}

/// Puts back the text that rows keep apart.
fn with_text(mut body: ItemBody, whole: String) -> ItemBody {
    match &mut body {
        ItemBody::Assistant { text, .. } | ItemBody::Reasoning { text, .. } => *text = whole,
        ItemBody::Tool(call) => call.output = whole,
        _ => {}
    }
    body
}

/// Messages in full, and one line for each thing the agent did. Thoughts are left out.
fn markdown(title: &str, agent: &str, items: &[ItemBody]) -> String {
    let mut out = format!("# {}\n", title.trim());
    let mut speaker = "";
    let mut in_list = false;
    for body in items {
        let (who, text, is_line) = match body {
            ItemBody::User {
                text,
                attachments,
                comments,
                ..
            } => (t!("You", "Vous"), said(text, attachments, comments), false),
            ItemBody::Assistant { text, .. } => (agent, text.trim().to_owned(), false),
            ItemBody::Plan { markdown } => (
                agent,
                t!(
                    format!("Plan:\n\n{}", markdown.trim()),
                    format!("Plan :\n\n{}", markdown.trim())
                ),
                false,
            ),
            ItemBody::Todo { steps } => (agent, checklist(steps), false),
            ItemBody::Tool(call) => (agent, tool(call), true),
            ItemBody::Answered { questions, answers } => {
                (t!("You", "Vous"), answered(questions, answers), false)
            }
            ItemBody::Notice { text, .. } => (
                agent,
                format!("> {}", text.trim().replace('\n', "\n> ")),
                false,
            ),
            ItemBody::Reasoning { .. }
            | ItemBody::Compacted { .. }
            | ItemBody::Setup { .. }
            | ItemBody::Unknown => {
                continue;
            }
        };
        if text.is_empty() {
            continue;
        }
        if who != speaker {
            out.push_str(&format!("\n## {who}\n"));
            speaker = who;
            in_list = false;
        }
        if !(is_line && in_list) {
            out.push('\n');
        }
        in_list = is_line;
        out.push_str(&text);
        out.push('\n');
    }
    out
}

fn said(text: &str, attachments: &[Attachment], comments: &[ReviewComment]) -> String {
    let mut parts = Vec::new();
    if !text.trim().is_empty() {
        parts.push(text.trim().to_owned());
    }
    if !attachments.is_empty() {
        let names: Vec<String> = attachments
            .iter()
            .map(|file| {
                t!(
                    format!("- Attached: {}", file.name),
                    format!("- Pièce jointe : {}", file.name)
                )
            })
            .collect();
        parts.push(names.join("\n"));
    }
    parts.extend(comments.iter().map(|comment| {
        t!(
            format!(
                "On {}:\n\n{}\n\n{}",
                code(&lines_of(comment)),
                fence(comment.excerpt.trim_end()),
                comment.text.trim()
            ),
            format!(
                "Sur {} :\n\n{}\n\n{}",
                code(&lines_of(comment)),
                fence(comment.excerpt.trim_end()),
                comment.text.trim()
            )
        )
    }));
    parts.join("\n\n")
}

/// Each question with what was answered.
pub fn answered(questions: &[Question], answers: &BTreeMap<String, Vec<String>>) -> String {
    let lines = questions.iter().map(|question| {
        let given = answers.get(&question.id).map(|given| given.join(", "));
        let given = given.filter(|given| !given.trim().is_empty());
        format!(
            "**{}** {}",
            question.text.trim(),
            given.as_deref().unwrap_or(t!("Skipped", "Ignorée"))
        )
    });
    lines.collect::<Vec<_>>().join("\n\n")
}

fn checklist(steps: &[PlanStep]) -> String {
    let lines: Vec<String> = steps
        .iter()
        .map(|step| {
            let mark = if step.status == StepStatus::Done {
                'x'
            } else {
                ' '
            };
            format!("- [{mark}] {}", step.text.trim())
        })
        .collect();
    lines.join("\n")
}

fn tool(call: &ToolCall) -> String {
    let state = match call.status {
        ToolStatus::Failed => t!(", failed", ", échec"),
        ToolStatus::Cancelled => t!(", not run to the end", ", pas exécuté jusqu’au bout"),
        ToolStatus::Running | ToolStatus::Completed | ToolStatus::Unknown => "",
    };
    format!("- {}: {}{state}", call.name, code(&call.title))
}

/// The longest run of backticks in a text.
fn backticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// Inline code, whatever is in it.
fn code(text: &str) -> String {
    let text = text.replace('\n', " ");
    match backticks(&text) {
        0 => format!("`{text}`"),
        run => {
            let marks = "`".repeat(run + 1);
            format!("{marks} {text} {marks}")
        }
    }
}

fn fence(text: &str) -> String {
    let marks = "`".repeat(backticks(text).max(2) + 1);
    format!("{marks}\n{text}\n{marks}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(title: &str, status: ToolStatus) -> ItemBody {
        ItemBody::Tool(ToolCall {
            name: "Bash".into(),
            kind: ToolKind::Command,
            title: title.into(),
            status,
            input: serde_json::Value::Null,
            output: String::new(),
            output_truncated: false,
            exit_code: None,
            changes: Vec::new(),
            ended_at: None,
            background: false,
            agent: None,
        })
    }

    fn assistant(text: &str) -> ItemBody {
        with_text(
            ItemBody::Assistant {
                text: String::new(),
                streaming: false,
            },
            text.into(),
        )
    }

    #[test]
    fn a_conversation_reads_well_as_text() {
        let items = [
            ItemBody::User {
                text: "Répare ça\n".into(),
                attachments: vec![Attachment {
                    id: "a".into(),
                    name: "é.png".into(),
                    mime: "image/png".into(),
                    size: 1,
                }],
                comments: vec![ReviewComment {
                    path: "a.rs".into(),
                    start_line: 1,
                    end_line: 2,
                    excerpt: "```\n".into(),
                    text: "why".into(),
                }],
                fresh: false,
                state: MessageState::Sent,
            },
            ItemBody::Reasoning {
                text: "hidden".into(),
                streaming: false,
            },
            call("ls", ToolStatus::Completed),
            call("echo `x`", ToolStatus::Failed),
            assistant("  Done. "),
            assistant(""),
            ItemBody::Todo {
                steps: vec![PlanStep {
                    text: "a".into(),
                    status: StepStatus::Done,
                }],
            },
        ];
        assert_eq!(
            markdown(" T ", "Claude Code", &items),
            "# T\n\n## You\n\nRépare ça\n\n- Attached: é.png\n\nOn `a.rs:1-2`:\n\n````\n```\n````\n\nwhy\n\n## Claude Code\n\n- Bash: `ls`\n- Bash: `` echo `x` ``, failed\n\nDone.\n\n- [x] a\n"
        );
    }

    #[test]
    fn an_empty_conversation_has_its_title() {
        assert_eq!(markdown("é", "a", &[]), "# é\n");
    }
}
