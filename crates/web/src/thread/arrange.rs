//! What a conversation shows, in order: which rows make a group, what a finished turn
//! folds away, and what stands for the work in progress. Pure: positions in, parts out.

use crate::prefs::ToolCalls;
use rustycrew_proto::*;
use std::collections::{HashMap, HashSet};

/// Texts are read up to here to tell an answer from a remark.
const READ: usize = 400;
/// A reply shorter than this may only close a longer one.
const THIN: usize = 260;
/// Shorter replies before a steer are not worth keeping in sight.
const SUBSTANTIAL: usize = 120;

/// What the layout needs to know of something the agent wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub blank: bool,
    pub streaming: bool,
    /// Characters, counted up to a few hundred.
    chars: usize,
    /// Short, without titles, code, tables or lists.
    thin: bool,
    /// `Let me check…`
    narration: bool,
}

impl Reply {
    pub fn read(text: &str, streaming: bool) -> Self {
        let text = text.trim();
        let chars = text.chars().take(READ + 1).count();
        Self {
            blank: text.is_empty(),
            streaming,
            chars,
            thin: chars <= THIN && !is_structured(text),
            narration: chars < 320 && !text.contains("\n\n") && narrates(text),
        }
    }

    fn is_substantial(self) -> bool {
        self.chars >= SUBSTANTIAL && !self.narration
    }
}

fn is_structured(text: &str) -> bool {
    let is_item = |line: &str| {
        let line = line.trim_start();
        let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit());
        line.starts_with("- ")
            || line.starts_with("* ")
            || (numbered.len() < line.len() && numbered.starts_with(". "))
    };
    let rich = |line: &str| ["#", "```", "|"].iter().any(|mark| line.starts_with(mark));
    text.lines().any(rich) || text.lines().filter(|line| is_item(line)).nth(1).is_some()
}

/// First-person progress notes, in English only.
fn narrates(text: &str) -> bool {
    // What agents write, matched and not translated.
    const STARTS: [&str; 12] = [
        "let me ",     // not translated
        "now let me ", // not translated
        "i'll ",       // not translated
        "i’ll ",       // not translated
        "now i'll ",   // not translated
        "now i’ll ",   // not translated
        "i will ",     // not translated
        "i'm ",        // not translated
        "i’m ",        // not translated
        "i am ",       // not translated
        "now i'm ",    // not translated
        "now i’m ",    // not translated
    ];
    const ANSWERS: [&str; 8] = [
        "let me know",    // not translated
        "let me be ",     // not translated
        "let me summari", // not translated
        "let me explain", // not translated
        "let me clarify", // not translated
        "let me recap",   // not translated
        "let me answer",  // not translated
        "let me restate", // not translated
    ];
    let start: String = text.chars().take(24).collect::<String>().to_lowercase();
    STARTS.iter().any(|opening| start.starts_with(opening))
        && !ANSWERS.iter().any(|opening| start.starts_with(opening))
}

/// What a row is, without its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    User(MessageState),
    Reply(Reply),
    Thought {
        blank: bool,
    },
    Tool(ToolKind, ToolStatus),
    Agent(ToolStatus),
    Todo,
    Plan,
    Notice(NoticeLevel),
    Compacted(CompactState),
    Answered,
    Setup {
        open: bool,
        failed: bool,
    },
    /// Something only a newer server knows.
    Unknown,
}

impl Kind {
    /// `text` is what the row keeps apart from its body.
    pub fn of(body: &ItemBody, text: &str) -> Self {
        match body {
            ItemBody::User { state, .. } => Self::User(*state),
            ItemBody::Assistant { streaming, .. } => Self::Reply(Reply::read(text, *streaming)),
            ItemBody::Reasoning { .. } => Self::Thought {
                blank: text.trim_start().is_empty(),
            },
            ItemBody::Tool(call) if is_agent(call) => Self::Agent(call.status),
            ItemBody::Tool(call) => Self::Tool(call.kind, call.status),
            ItemBody::Todo { .. } => Self::Todo,
            ItemBody::Plan { .. } => Self::Plan,
            ItemBody::Notice { level, .. } => Self::Notice(*level),
            ItemBody::Compacted { state, .. } => Self::Compacted(*state),
            ItemBody::Answered { .. } => Self::Answered,
            ItemBody::Setup { steps, .. } => Self::Setup {
                open: body.is_open(),
                failed: steps.iter().any(|step| step.state == SetupState::Failed),
            },
            ItemBody::Unknown => Self::Unknown,
        }
    }

    fn is_shown(self, display: ToolCalls) -> bool {
        match (self, display) {
            (Self::Reply(reply), _) => !reply.blank,
            (Self::Thought { blank }, ToolCalls::All | ToolCalls::Failures) => !blank,
            (Self::Agent(status), ToolCalls::Failures) => status != ToolStatus::Completed,
            (Self::Agent(status), ToolCalls::Hidden) => status == ToolStatus::Running,
            (Self::Tool(..) | Self::Thought { .. } | Self::Todo, ToolCalls::Hidden) => false,
            _ => true,
        }
    }

    /// Something the agent did or said, as opposed to what surrounds it.
    fn is_result(self) -> bool {
        matches!(
            self,
            Self::Reply(Reply { blank: false, .. }) | Self::Tool(..) | Self::Agent(_) | Self::Plan
        )
    }
}

/// Whether a call is another agent at work.
pub fn is_agent(call: &ToolCall) -> bool {
    call.kind == ToolKind::Subagent || call.agent.is_some()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: ItemId,
    pub turn: Option<TurnId>,
    pub parent: Option<ItemId>,
    pub at: Millis,
    pub kind: Kind,
}

/// What the layout needs to know of a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub id: TurnId,
    pub status: TurnStatus,
    pub started_at: Millis,
    pub ended_at: Option<Millis>,
    /// It left changes in files.
    pub changed: bool,
}

impl Stretch {
    pub fn of(turn: &Turn) -> Self {
        Self {
            id: turn.id.clone(),
            status: turn.status,
            started_at: turn.started_at,
            ended_at: turn.ended_at,
            changed: matches!(turn.checkpoint, Checkpoint::Ready { files, .. } if files > 0),
        }
    }
}

/// The line under a message: `Working for`, then `Worked for`, which folds the work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// Same line from the start of the work to its end. Also names the fold.
    pub key: String,
    pub turn: TurnId,
    pub status: TurnStatus,
    /// What came after a message sent while the agent worked.
    pub continued: bool,
    pub from: Millis,
    pub to: Option<Millis>,
    /// Something is or would be folded.
    pub folds: bool,
    pub open: bool,
    /// Subagents still at work.
    pub agents: usize,
}

/// A piece of the conversation. Numbers are positions among the rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Row(usize),
    /// Tool calls in a row, and the thoughts between them.
    Work {
        rows: Vec<usize>,
        /// The agent is at it: one line that changes.
        live: bool,
    },
    /// Subagents started one after the other.
    Agents(Vec<usize>),
    Head(Head),
    /// The agent works and nothing else shows it. How many subagents it waits for.
    Thinking(usize),
    /// Why a turn stopped short.
    Failure(TurnId),
    /// What can be done with the answer.
    Footer {
        turn: TurnId,
        reply: Option<usize>,
        /// Not right under the answer.
        apart: bool,
    },
}

/// Everything the layout depends on besides the rows.
pub struct Situation<'a> {
    /// Oldest first.
    pub turns: &'a [Stretch],
    pub display: ToolCalls,
    /// What the reader folded or unfolded, by key.
    pub folds: &'a HashMap<String, bool>,
    /// The agent waits for the user.
    pub asked: bool,
}

/// The rows of the agent itself. The panel of the crew shows those of its subagents.
fn own_rows(entries: &[Entry]) -> Vec<usize> {
    let all = entries.iter().enumerate();
    all.filter(|(_, entry)| entry.parent.is_none())
        .map(|(at, _)| at)
        .collect()
}

/// Lays out rows without turns: what one subagent did. `live`: it is at it.
pub fn excerpt(entries: &[Entry], live: bool) -> Vec<Part> {
    let mut out = Parts::new(ToolCalls::All);
    for at in own_rows(entries) {
        out.add(at, entries[at].kind);
    }
    out.flush(live);
    out.done
}

/// Lays out the rows.
pub fn arrange(entries: &[Entry], situation: &Situation) -> Vec<Part> {
    let mut out = Parts::new(situation.display);
    let top = own_rows(entries);

    let newest = situation.turns.last().map(|turn| &turn.id);
    let mut seen: HashSet<&TurnId> = HashSet::new();
    // Messages that the agent has not read yet stay last.
    let mut unread = Vec::new();
    for rows in top.chunk_by(|a, b| entries[*a].turn == entries[*b].turn) {
        let id = entries[rows[0]].turn.as_ref();
        let turn = id
            .filter(|id| seen.insert(id))
            .and_then(|id| situation.turns.iter().rfind(|turn| turn.id == *id));
        let Some(turn) = turn else {
            rows.iter().for_each(|at| out.add(*at, entries[*at].kind));
            continue;
        };
        let part = TurnParts {
            entries,
            turn,
            situation,
            is_newest: newest == Some(&turn.id),
        };
        part.lay_out(rows, &mut out, &mut unread);
    }
    out.flush(false);
    // A turn that failed before its first row still has something to say.
    let newest_seen = situation
        .turns
        .iter()
        .rposition(|turn| seen.contains(&turn.id));
    for turn in &situation.turns[newest_seen.map_or(0, |at| at + 1)..] {
        let part = TurnParts {
            entries,
            turn,
            situation,
            is_newest: newest == Some(&turn.id),
        };
        part.lay_out(&[], &mut out, &mut unread);
    }
    out.done.extend(unread.into_iter().map(Part::Row));
    out.done
}

/// Collects rows, putting together what belongs together.
struct Parts {
    display: ToolCalls,
    done: Vec<Part>,
    work: Vec<(usize, Kind)>,
    agents: Vec<usize>,
}

impl Parts {
    fn new(display: ToolCalls) -> Self {
        Self {
            display,
            done: Vec::new(),
            work: Vec::new(),
            agents: Vec::new(),
        }
    }

    fn add(&mut self, at: usize, kind: Kind) {
        if !kind.is_shown(self.display) {
            return;
        }
        match kind {
            Kind::Tool(..) | Kind::Thought { .. } => {
                self.flush_agents();
                self.work.push((at, kind));
            }
            Kind::Agent(_) => {
                self.flush_work(false);
                self.agents.push(at);
            }
            _ => self.push(Part::Row(at)),
        }
    }

    fn push(&mut self, part: Part) {
        self.flush(false);
        self.done.push(part);
    }

    /// `live`: the agent may still add to the last group.
    fn flush(&mut self, live: bool) {
        self.flush_work(live);
        self.flush_agents();
    }

    fn flush_work(&mut self, live: bool) {
        let mut work = std::mem::take(&mut self.work);
        if self.display == ToolCalls::Failures && !live {
            work.retain(|(_, kind)| {
                matches!(
                    kind,
                    Kind::Tool(_, ToolStatus::Failed | ToolStatus::Running)
                )
            });
        }
        if !work.is_empty() {
            let rows = work.into_iter().map(|(at, _)| at).collect();
            self.done.push(Part::Work { rows, live });
        }
    }

    fn flush_agents(&mut self) {
        let agents = std::mem::take(&mut self.agents);
        if !agents.is_empty() {
            self.done.push(Part::Agents(agents));
        }
    }
}

/// A message of the user, and what the agent did until the next one.
struct Segment {
    message: Option<usize>,
    rows: Vec<usize>,
}

struct TurnParts<'a> {
    entries: &'a [Entry],
    turn: &'a Stretch,
    situation: &'a Situation<'a>,
    is_newest: bool,
}

impl TurnParts<'_> {
    fn kind(&self, at: usize) -> Kind {
        self.entries[at].kind
    }

    fn lay_out(&self, rows: &[usize], out: &mut Parts, unread: &mut Vec<usize>) {
        let running = self.turn.status == TurnStatus::Running;
        let segments = self.segments(rows, unread);
        let reply = self.final_reply(rows);
        let kept = if running {
            HashSet::new()
        } else {
            self.kept(rows, reply)
        };
        // The line of the turn goes where the work starts.
        let first = segments
            .iter()
            .position(|segment| !segment.rows.is_empty())
            .unwrap_or(segments.len().saturating_sub(1));
        for (at, segment) in segments.iter().enumerate() {
            if let Some(message) = segment.message {
                out.push(Part::Row(message));
            }
            let next = segments.get(at + 1).and_then(|next| next.message);
            let mut head = self.head(segment, at > first, next);
            let folded = |row: &usize| !kept.contains(row) && self.is_foldable(*row);
            // Nobody opens a fold to read that the context was compacted.
            let worth = |row: &&usize| {
                folded(row)
                    && !matches!(self.kind(**row), Kind::Compacted(_))
                    && self.kind(**row).is_shown(self.situation.display)
            };
            head.folds = !running && segment.rows.iter().any(|row| worth(&row));
            head.open = running || !head.folds || self.is_open(&head.key);
            let open = head.open;
            if at == first || (at > first && head.folds) {
                out.push(Part::Head(head));
            }
            for row in segment.rows.iter().filter(|row| open || !folded(row)) {
                let kind = self.kind(*row);
                // An answer without a word still ends the turn.
                if reply == Some(*row) && !kind.is_shown(self.situation.display) {
                    out.push(Part::Row(*row));
                } else {
                    out.add(*row, kind);
                }
            }
        }
        if running {
            self.finish_live(rows, out);
        } else {
            self.finish(rows, reply, out);
        }
    }

    fn segments(&self, rows: &[usize], unread: &mut Vec<usize>) -> Vec<Segment> {
        let mut segments = vec![Segment {
            message: None,
            rows: Vec::new(),
        }];
        for (n, &row) in rows.iter().enumerate() {
            let starts = match self.kind(row) {
                Kind::User(MessageState::Pending) if n > 0 => {
                    unread.push(row);
                    continue;
                }
                Kind::User(MessageState::Cancelled) => n == 0,
                Kind::User(_) => true,
                _ => false,
            };
            let last = segments.len() - 1;
            if !starts {
                segments[last].rows.push(row);
            } else if segments[last].message.is_none() && segments[last].rows.is_empty() {
                segments[last].message = Some(row);
            } else {
                segments.push(Segment {
                    message: Some(row),
                    rows: Vec::new(),
                });
            }
        }
        segments
    }

    fn head(&self, segment: &Segment, continued: bool, next: Option<usize>) -> Head {
        let steer = segment.message.filter(|_| continued);
        let until = next.map(|at| self.entries[at].at).filter(|_| continued);
        Head {
            key: steer.map_or_else(
                || format!("turn {}", self.turn.id),
                |at| format!("steer {}", self.entries[at].id),
            ),
            turn: self.turn.id.clone(),
            status: self.turn.status,
            continued,
            from: steer.map_or(self.turn.started_at, |at| self.entries[at].at),
            to: until.or(self.turn.ended_at),
            folds: false,
            open: true,
            agents: segment
                .rows
                .iter()
                .filter(|at| self.kind(**at) == Kind::Agent(ToolStatus::Running))
                .count(),
        }
    }

    /// The latest turn stays open when the user stopped it, until the next one starts.
    fn is_open(&self, key: &str) -> bool {
        let chosen = self.situation.folds.get(key).copied();
        chosen.unwrap_or(self.is_newest && self.turn.status == TurnStatus::Interrupted)
    }

    fn final_reply(&self, rows: &[usize]) -> Option<usize> {
        let reply = |blank: bool| {
            rows.iter()
                .rfind(|at| matches!(self.kind(**at), Kind::Reply(reply) if reply.blank == blank))
                .copied()
        };
        let silent = || {
            let nothing = !rows.iter().any(|at| self.kind(*at).is_result());
            reply(true).filter(|_| self.turn.status == TurnStatus::Completed && nothing)
        };
        reply(false).or_else(silent)
    }

    /// Whether the kind of a row lets it be folded away at all.
    fn is_foldable(&self, at: usize) -> bool {
        !matches!(
            self.kind(at),
            Kind::User(_)
                | Kind::Answered
                | Kind::Plan
                | Kind::Notice(NoticeLevel::Error)
                | Kind::Setup { failed: true, .. }
        )
    }

    /// The rows of a finished turn that stay in sight when it is folded.
    fn kept(&self, rows: &[usize], reply: Option<usize>) -> HashSet<usize> {
        let mut kept: HashSet<usize> = reply.into_iter().collect();
        let compacted = |at: &&usize| matches!(self.kind(**at), Kind::Compacted(_));
        kept.extend(rows.iter().rfind(compacted));
        let urgent = |at: &&usize| {
            matches!(
                self.kind(**at),
                Kind::Agent(ToolStatus::Running | ToolStatus::Failed)
            )
        };
        kept.extend(rows.iter().filter(urgent).take(3));
        if let Some(reply) = reply {
            let failed = |at: &&usize| {
                **at > reply && matches!(self.kind(**at), Kind::Tool(_, ToolStatus::Failed))
            };
            kept.extend(rows.iter().filter(failed));
            kept.extend(self.long_answer_before(rows, reply));
        }
        for (n, at) in rows.iter().enumerate().skip(1) {
            let Kind::Reply(before) = self.kind(rows[n - 1]) else {
                continue;
            };
            let keeps = match self.kind(*at) {
                Kind::Answered => !before.blank,
                Kind::User(_) => before.is_substantial(),
                _ => false,
            };
            if keeps {
                kept.insert(rows[n - 1]);
            }
        }
        kept
    }

    /// The real answer, when the last reply only closes it.
    fn long_answer_before(&self, rows: &[usize], reply: usize) -> Option<usize> {
        let Kind::Reply(last) = self.kind(reply) else {
            return None;
        };
        if !last.thin {
            return None;
        }
        let end = rows.iter().position(|at| *at == reply)?;
        let mut work = 0;
        for at in rows[..end].iter().rev() {
            match self.kind(*at) {
                Kind::Reply(answer) if answer.chars < 180 => {}
                Kind::Reply(answer) => {
                    let long = answer.chars * 2 >= last.chars * 3
                        && (work == 0 || answer.chars >= READ)
                        && !answer.narration;
                    return long.then_some(*at);
                }
                Kind::Tool(..) if work == 0 => work += 1,
                _ => return None,
            }
        }
        None
    }

    fn finish_live(&self, rows: &[usize], out: &mut Parts) {
        out.flush_work(true);
        let last = out.done.last().cloned();
        out.flush(false);
        if matches!(last, Some(Part::Work { live: true, .. })) || self.situation.asked {
            return;
        }
        let last = rows
            .iter()
            .rfind(|at| !matches!(self.kind(**at), Kind::User(MessageState::Pending)))
            .map(|at| self.kind(*at));
        let shown = match last {
            Some(Kind::Reply(reply)) => reply.streaming && !reply.blank,
            Some(Kind::Setup { open, .. }) => open,
            Some(Kind::Compacted(state)) => state == CompactState::Running,
            _ => false,
        };
        if !shown {
            let agents = rows
                .iter()
                .filter(|at| self.kind(**at) == Kind::Agent(ToolStatus::Running));
            let waits = last == Some(Kind::Agent(ToolStatus::Running));
            out.push(Part::Thinking(if waits { agents.count() } else { 0 }));
        }
    }

    fn finish(&self, rows: &[usize], reply: Option<usize>, out: &mut Parts) {
        out.flush(false);
        let nothing = !rows.iter().any(|at| self.kind(*at).is_result());
        let short = match self.turn.status {
            TurnStatus::Failed => true,
            TurnStatus::Interrupted => nothing,
            TurnStatus::Completed | TurnStatus::Running | TurnStatus::Unknown => false,
        };
        let apart = short || out.done.last() != reply.map(Part::Row).as_ref();
        if short {
            out.push(Part::Failure(self.turn.id.clone()));
        }
        if reply.is_some() || self.turn.changed {
            out.push(Part::Footer {
                turn: self.turn.id.clone(),
                reply,
                apart,
            });
        }
    }
}

/// Parts shown when a conversation opens, and added each time the top is reached.
pub const STEP: usize = 60;

/// The ordinal to show from, `STEP` parts before `floor`, or before the end without one.
pub fn lower(ordinals: &[i64], floor: Option<i64>) -> Option<i64> {
    let first_shown = floor.map_or(ordinals.len(), |floor| {
        ordinals.partition_point(|ordinal| *ordinal < floor)
    });
    ordinals.get(first_shown.saturating_sub(STEP)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ToolStatus::{Completed, Failed, Running};

    const SAID: Kind = Kind::User(MessageState::Sent);
    const STEER: Kind = Kind::User(MessageState::Read);
    const THOUGHT: Kind = Kind::Thought { blank: false };

    fn tool(status: ToolStatus) -> Kind {
        Kind::Tool(ToolKind::Command, status)
    }

    fn reply(chars: usize) -> Kind {
        Kind::Reply(Reply::read(&"é".repeat(chars), false))
    }

    /// Rows of one turn each: `(turn, kind)`. Ids are `i0`, `i1`…, a second apart.
    fn entries(list: &[(&str, Kind)]) -> Vec<Entry> {
        (0..)
            .zip(list)
            .map(|(n, (turn, kind))| Entry {
                id: format!("i{n}").into(),
                turn: (!turn.is_empty()).then(|| (*turn).into()),
                parent: None,
                at: i64::from(n) * 1000,
                kind: *kind,
            })
            .collect()
    }

    fn turn(id: &str, status: TurnStatus) -> Stretch {
        Stretch {
            id: id.into(),
            status,
            started_at: 0,
            ended_at: (status != TurnStatus::Running).then_some(60_000),
            changed: false,
        }
    }

    fn parts_with(
        entries: &[Entry],
        turns: &[Stretch],
        display: ToolCalls,
        folds: &[(&str, bool)],
        asked: bool,
    ) -> Vec<String> {
        let folds = folds
            .iter()
            .map(|(key, open)| ((*key).to_owned(), *open))
            .collect();
        let situation = Situation {
            turns,
            display,
            folds: &folds,
            asked,
        };
        describe(&arrange(entries, &situation))
    }

    fn parts(entries: &[Entry], turns: &[Stretch]) -> Vec<String> {
        parts_with(entries, turns, ToolCalls::All, &[], false)
    }

    /// Short words, so that a failure can be read.
    fn describe(parts: &[Part]) -> Vec<String> {
        parts
            .iter()
            .map(|part| match part {
                Part::Row(at) => format!("{at}"),
                Part::Work { rows, live } => {
                    format!("{}{rows:?}", if *live { "live" } else { "work" })
                }
                Part::Agents(rows) => format!("agents{rows:?}"),
                Part::Head(head) => {
                    let state = match (head.folds, head.open) {
                        (false, _) => "plain",
                        (true, true) => "open",
                        (true, false) => "folded",
                    };
                    let more = if head.continued { "continued " } else { "" };
                    format!("{more}{state}")
                }
                Part::Thinking(0) => "thinking".to_owned(),
                Part::Thinking(n) => format!("waiting {n}"),
                Part::Failure(turn) => format!("failure {turn}"),
                Part::Footer { apart, .. } => {
                    if *apart { "footer apart" } else { "footer" }.to_owned()
                }
            })
            .collect()
    }

    #[test]
    fn a_finished_turn_folds_what_came_before_its_answer() {
        let rows = entries(&[
            ("a", SAID),
            ("a", THOUGHT),
            ("a", tool(Failed)),
            ("a", reply(30)),
            ("a", tool(Completed)),
            ("a", reply(300)),
        ]);
        let turns = [turn("a", TurnStatus::Completed)];
        assert_eq!(parts(&rows, &turns), ["0", "folded", "5", "footer"]);
        let open = parts_with(&rows, &turns, ToolCalls::All, &[("turn a", true)], false);
        assert_eq!(
            open,
            ["0", "open", "work[1, 2]", "3", "work[4]", "5", "footer"]
        );
    }

    #[test]
    fn the_line_of_the_turn_is_the_same_before_and_after_its_end() {
        let rows = entries(&[("a", SAID), ("a", tool(Completed)), ("a", reply(9))]);
        let key = |status| {
            let folds = HashMap::new();
            let turns = [turn("a", status)];
            let situation = Situation {
                turns: &turns,
                display: ToolCalls::All,
                folds: &folds,
                asked: false,
            };
            match &arrange(&rows, &situation)[1] {
                Part::Head(head) => head.key.clone(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(key(TurnStatus::Running), key(TurnStatus::Completed));
    }

    #[test]
    fn a_turn_with_only_an_answer_folds_nothing() {
        let rows = entries(&[("a", SAID), ("a", reply(5))]);
        let turns = [turn("a", TurnStatus::Completed)];
        assert_eq!(parts(&rows, &turns), ["0", "plain", "1", "footer"]);
        // Nor does one that was only compacted.
        let rows = entries(&[
            ("a", SAID),
            ("a", Kind::Compacted(CompactState::Failed)),
            ("a", Kind::Compacted(CompactState::Done)),
            ("a", reply(5)),
        ]);
        assert_eq!(
            parts(&rows, &turns),
            ["0", "plain", "1", "2", "3", "footer"]
        );
    }

    #[test]
    fn working_shows_one_live_group_or_thinking() {
        let turns = [turn("a", TurnStatus::Running)];
        let start = [("a", SAID)];
        assert_eq!(parts(&entries(&start), &turns), ["0", "plain", "thinking"]);
        assert_eq!(parts(&[], &turns), ["plain", "thinking"]);
        let rows = entries(&[("a", SAID), ("a", reply(5)), ("a", tool(Completed))]);
        assert_eq!(parts(&rows, &turns), ["0", "plain", "1", "live[2]"]);
        // An answer on its way needs no other sign of life.
        let growing = Kind::Reply(Reply::read("é", true));
        let rows = entries(&[("a", SAID), ("a", tool(Completed)), ("a", growing)]);
        assert_eq!(parts(&rows, &turns), ["0", "plain", "work[1]", "2"]);
        // Before its first word, thinking goes on.
        let rows = entries(&[("a", SAID), ("a", Kind::Reply(Reply::read("", true)))]);
        assert_eq!(parts(&rows, &turns), ["0", "plain", "thinking"]);
        // Nor when the user has to answer.
        let rows = entries(&start);
        assert_eq!(
            parts_with(&rows, &turns, ToolCalls::All, &[], true),
            ["0", "plain"]
        );
    }

    #[test]
    fn subagents_stay_out_of_groups() {
        let rows = entries(&[
            ("a", SAID),
            ("a", tool(Completed)),
            ("a", Kind::Agent(Running)),
            ("a", Kind::Agent(Running)),
        ]);
        let turns = [turn("a", TurnStatus::Running)];
        assert_eq!(
            parts(&rows, &turns),
            ["0", "plain", "work[1]", "agents[2, 3]", "waiting 2"]
        );
        let mut rows = entries(&[
            ("a", SAID),
            ("a", Kind::Agent(Completed)),
            ("a", Kind::Agent(Failed)),
            ("a", Kind::Agent(Running)),
            ("a", Kind::Agent(Running)),
            ("a", Kind::Agent(Running)),
            ("a", reply(5)),
        ]);
        let turns = [turn("a", TurnStatus::Completed)];
        assert_eq!(
            parts(&rows, &turns),
            ["0", "folded", "agents[2, 3, 4]", "6", "footer"]
        );
        // What a subagent does is not part of the conversation.
        rows.push(Entry {
            parent: Some("i3".into()),
            ..entries(&[("a", tool(Completed))]).remove(0)
        });
        let expected = ["0", "folded", "agents[2, 3, 4]", "6", "footer"];
        assert_eq!(parts(&rows, &turns), expected);
    }

    #[test]
    fn what_a_subagent_did_has_no_turns() {
        let mut rows = entries(&[
            ("a", reply(5)),
            ("a", tool(Completed)),
            ("a", tool(Running)),
        ]);
        assert_eq!(describe(&excerpt(&rows, true)), ["0", "live[1, 2]"]);
        assert_eq!(describe(&excerpt(&rows, false)), ["0", "work[1, 2]"]);
        rows[1].parent = Some("i0".into());
        assert_eq!(describe(&excerpt(&rows, false)), ["0", "work[2]"]);
        assert!(excerpt(&[], true).is_empty());
    }

    #[test]
    fn a_message_sent_meanwhile_starts_a_part_of_its_own() {
        let rows = entries(&[
            ("a", SAID),
            ("a", tool(Completed)),
            ("a", reply(200)),
            ("a", STEER),
            ("a", tool(Completed)),
            ("a", reply(10)),
        ]);
        let done = [turn("a", TurnStatus::Completed)];
        assert_eq!(
            parts(&rows, &done),
            ["0", "folded", "2", "3", "continued folded", "5", "footer"]
        );
        let running = [turn("a", TurnStatus::Running)];
        assert_eq!(
            parts(&rows, &running),
            [
                "0", "plain", "work[1]", "2", "3", "work[4]", "5", "thinking"
            ]
        );
        // Unread, it waits at the end.
        let mut rows = rows;
        rows[3].kind = Kind::User(MessageState::Pending);
        assert_eq!(
            parts(&rows, &running),
            [
                "0", "plain", "work[1]", "2", "work[4]", "5", "thinking", "3"
            ]
        );
        // Two messages in a row share one line.
        let rows = entries(&[("a", SAID), ("a", STEER), ("a", reply(5))]);
        assert_eq!(parts(&rows, &done), ["0", "1", "plain", "2", "footer"]);
    }

    #[test]
    fn what_matters_stays_in_sight() {
        let done = [turn("a", TurnStatus::Completed)];
        let rows = entries(&[
            ("a", SAID),
            ("a", reply(10)),
            ("a", Kind::Answered),
            ("a", Kind::Notice(NoticeLevel::Warning)),
            ("a", Kind::Notice(NoticeLevel::Error)),
            ("a", Kind::Plan),
            ("a", reply(300)),
            ("a", tool(Completed)),
            ("a", tool(Failed)),
        ]);
        assert_eq!(
            parts(&rows, &done),
            [
                "0",
                "folded",
                "1",
                "2",
                "4",
                "5",
                "6",
                "work[8]",
                "footer apart"
            ]
        );
    }

    #[test]
    fn a_sign_off_does_not_hide_the_answer() {
        let done = [turn("a", TurnStatus::Completed)];
        let with = |answer: usize, tools: usize, last: usize| {
            let mut list = vec![("a", SAID), ("a", reply(answer))];
            list.extend(vec![("a", tool(Completed)); tools]);
            list.push(("a", reply(last)));
            parts(&entries(&list), &done).contains(&"1".to_owned())
        };
        assert!(with(180, 0, 120));
        assert!(!with(179, 0, 20));
        assert!(!with(180, 0, 121));
        assert!(!with(399, 1, 20));
        assert!(with(400, 1, 20));
        assert!(!with(400, 2, 20));
        assert!(with(400, 0, 260));
        assert!(!with(400, 0, 261));
    }

    #[test]
    fn turns_that_stop_short_say_so() {
        let stopped = [turn("a", TurnStatus::Interrupted)];
        let rows = entries(&[("a", SAID)]);
        assert_eq!(parts(&rows, &stopped), ["0", "plain", "failure a"]);
        let rows = entries(&[("a", SAID), ("a", tool(Completed)), ("a", reply(5))]);
        assert_eq!(
            parts(&rows, &stopped),
            ["0", "open", "work[1]", "2", "footer"]
        );
        // The next turn folds it.
        let turns = [stopped[0].clone(), turn("b", TurnStatus::Running)];
        assert_eq!(
            parts(&rows, &turns),
            ["0", "folded", "2", "footer", "plain", "thinking"]
        );
        let failed = [turn("a", TurnStatus::Failed)];
        assert_eq!(
            parts(&rows, &failed),
            ["0", "folded", "2", "failure a", "footer apart"]
        );
        assert_eq!(parts(&[], &failed), ["plain", "failure a"]);
    }

    #[test]
    fn an_answer_without_a_word_is_said_once() {
        let done = [turn("a", TurnStatus::Completed)];
        let blank = Kind::Reply(Reply::read(" \n", false));
        assert_eq!(
            parts(&entries(&[("a", SAID), ("a", blank)]), &done),
            ["0", "plain", "1", "footer"]
        );
        let rows = entries(&[("a", SAID), ("a", tool(Completed)), ("a", blank)]);
        assert_eq!(parts(&rows, &done), ["0", "folded"]);
    }

    #[test]
    fn the_preference_hides_work() {
        let rows = entries(&[
            ("a", SAID),
            ("a", tool(Failed)),
            ("a", THOUGHT),
            ("a", tool(Completed)),
            ("a", reply(5)),
            ("a", tool(Completed)),
        ]);
        let turns = [turn("a", TurnStatus::Running)];
        assert_eq!(
            parts_with(&rows, &turns, ToolCalls::Failures, &[], false),
            ["0", "plain", "work[1]", "4", "live[5]"]
        );
        assert_eq!(
            parts_with(&rows, &turns, ToolCalls::Hidden, &[], false),
            ["0", "plain", "4", "thinking"]
        );
        let done = [turn("a", TurnStatus::Completed)];
        assert_eq!(
            parts_with(&rows, &done, ToolCalls::Hidden, &[], false),
            ["0", "plain", "4", "footer"]
        );
    }

    #[test]
    fn rows_without_a_known_turn_show_as_they_are() {
        let rows = entries(&[
            ("", Kind::Notice(NoticeLevel::Info)),
            ("gone", SAID),
            ("gone", tool(Completed)),
            ("a", SAID),
            ("gone", reply(5)),
            ("a", reply(5)),
        ]);
        let turns = [turn("a", TurnStatus::Completed)];
        // A turn that comes back does not get a second line and footer.
        assert_eq!(
            parts(&rows, &turns),
            ["0", "1", "work[2]", "3", "plain", "4", "5"]
        );
        assert_eq!(parts(&[], &[]), Vec::<String>::new());
    }

    #[test]
    fn replies_are_told_apart() {
        assert!(Reply::read("", false).blank);
        assert!(Reply::read("Let me check the tests.", false).narration);
        assert!(!Reply::read("Let me know if you want more.", false).narration);
        assert!(!Reply::read("Let me check.\n\nIt works.", false).narration);
        assert!(Reply::read("- one item", false).thin);
        assert!(!Reply::read("- a\n- b", false).thin);
        assert!(!Reply::read("1. a\n2. b", false).thin);
        assert!(!Reply::read("```\nx\n```", false).thin);
        assert_eq!(Reply::read(&"é".repeat(5000), false).chars, READ + 1);
    }

    #[test]
    fn older_parts_show_a_step_at_a_time() {
        let ordinals: Vec<i64> = (0..STEP as i64 * 2 + 1).collect();
        let first = lower(&ordinals, None);
        assert_eq!(first, Some(STEP as i64 + 1));
        assert_eq!(lower(&ordinals, first), Some(1));
        assert_eq!(lower(&ordinals, Some(1)), Some(0));
        assert_eq!(lower(&ordinals, Some(0)), Some(0));
        assert_eq!(lower(&[], None), None);
        assert_eq!(lower(&[5], None), Some(5));
        // Rows with the same place stay together.
        assert_eq!(lower(&[1, 2, 2], Some(2)), Some(1));
    }
}
