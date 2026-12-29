//! Who comes first, who is folded away and what a phase shows. Pure: a crew in, lists out.

use super::words;
use rustycrew_i18n::t;
use rustycrew_proto::*;
use std::collections::{HashMap, HashSet};

/// Members of a phase shown before the finished ones are folded.
pub const ROOM: usize = 6;
/// Waiting ones shown besides those at work, in a phase with many.
const NEXT: usize = 2;
/// Most jobs that ended a moment ago and are not folded yet.
const RECENT: usize = 3;

/// A line of the list on the left: a workflow, or a subagent called by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: CrewId,
    pub is_run: bool,
    pub state: CrewState,
    /// Somebody in it began or ended then.
    pub changed_at: Millis,
    pub started_at: Millis,
    pub ended_at: Option<Millis>,
}

impl Job {
    fn rank(&self) -> u8 {
        match self.state {
            CrewState::Waiting => 0,
            CrewState::Running => 1,
            CrewState::Queued | CrewState::Unknown => 2,
            CrewState::Done | CrewState::Failed | CrewState::Stopped => 3,
        }
    }
}

pub fn job_id(row: &ItemId) -> CrewId {
    CrewId {
        row: row.clone(),
        index: None,
    }
}

fn changed_at(member: &CrewMember) -> Millis {
    let dates = [member.started_at, member.ended_at];
    let last = dates.into_iter().flatten().max();
    last.unwrap_or_default().max(member.created_at)
}

/// What a workflow shows for itself: one of its members may wait for the user.
pub fn run_state(run: &CrewRun, members: &[&CrewMember]) -> CrewState {
    let asks = members
        .iter()
        .any(|member| member.state == CrewState::Waiting);
    if asks && !run.state.is_over() {
        CrewState::Waiting
    } else {
        run.state
    }
}

/// Everybody, what needs the user first, then what is at work, the newest change first.
pub fn jobs(crew: &Crew) -> Vec<Job> {
    let mut inside: HashMap<&ItemId, Vec<&CrewMember>> = HashMap::new();
    for member in crew.members.iter().filter(|m| m.id.index.is_some()) {
        inside.entry(&member.id.row).or_default().push(member);
    }
    let runs = crew.runs.iter().map(|run| {
        let members = inside.get(&run.row).map_or(&[][..], Vec::as_slice);
        let newest = members.iter().map(|member| changed_at(member)).max();
        let own = run.ended_at.unwrap_or(run.created_at);
        Job {
            id: job_id(&run.row),
            is_run: true,
            state: run_state(run, members),
            changed_at: newest.unwrap_or(own).max(own),
            started_at: run.created_at,
            ended_at: run.ended_at,
        }
    });
    let alone = crew.members.iter().filter(|m| m.id.index.is_none());
    let alone = alone.map(|member| Job {
        id: member.id.clone(),
        is_run: false,
        state: member.state,
        changed_at: changed_at(member),
        started_at: member.started_at.unwrap_or(member.created_at),
        ended_at: member.ended_at,
    });
    let mut jobs: Vec<Job> = runs.chain(alone).collect();
    jobs.sort_by(|a, b| {
        let key = |job: &Job| (job.rank(), std::cmp::Reverse(job.changed_at));
        key(a).cmp(&key(b)).then_with(|| a.id.cmp(&b.id))
    });
    jobs
}

/// The list on the left.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub open: Vec<Job>,
    /// Behind one line, those that ended last first.
    pub folded: Vec<Job>,
}

/// Folds what is over. What ended after `since` stays in sight, for whoever was away. While the
/// list is `held`, under the pointer for instance, everybody keeps the place of `before`.
pub fn listed(jobs: Vec<Job>, before: Option<&Listed>, held: bool, since: Millis) -> Listed {
    let before: Vec<CrewId> = before
        .filter(|_| held)
        .map(|before| before.open.iter().map(|job| job.id.clone()).collect())
        .unwrap_or_default();
    let place = |job: &Job| before.iter().position(|id| *id == job.id);
    let mut recent = 0;
    // Among those that are over, the last to end comes first.
    let (mut open, mut folded): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(|job| {
        if !job.state.is_over() {
            return true;
        }
        let is_new = recent < RECENT && job.ended_at.is_some_and(|at| at > since);
        recent += usize::from(is_new);
        is_new || place(job).is_some()
    });
    open.sort_by_key(|job| place(job).unwrap_or(usize::MAX));
    folded.sort_by_key(|job| std::cmp::Reverse(job.changed_at));
    Listed { open, folded }
}

/// How many work, wait for their turn, and wait for the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub work: usize,
    pub wait: usize,
    pub need: usize,
}

pub fn counts(crew: &Crew) -> Counts {
    let mut counts = Counts::default();
    let mut busy: HashSet<&ItemId> = HashSet::new();
    for member in &crew.members {
        match member.state {
            CrewState::Running => counts.work += 1,
            CrewState::Queued => counts.wait += 1,
            CrewState::Waiting => counts.need += 1,
            _ => continue,
        }
        busy.insert(&member.id.row);
    }
    // A workflow between two members works all the same.
    let between = crew
        .runs
        .iter()
        .filter(|run| run.state == CrewState::Running && !busy.contains(&run.row));
    counts.work += between.count();
    counts
}

/// The member to open when nobody was chosen: the one that asks, else the last that began.
pub fn lead(members: &[&CrewMember]) -> Option<CrewId> {
    let with = |state: CrewState| {
        let found = members.iter().filter(move |member| member.state == state);
        found.max_by_key(|member| changed_at(member))
    };
    let lead = with(CrewState::Waiting)
        .or_else(|| with(CrewState::Running))
        .or_else(|| with(CrewState::Failed))
        .or_else(|| members.iter().max_by_key(|member| changed_at(member)));
    lead.map(|member| member.id.clone())
}

/// A phase of a workflow with its members, in the order of the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    /// Empty for members outside of any phase, when there are no others.
    pub title: String,
    pub members: Vec<(CrewId, CrewState)>,
    /// Somebody works there now, or it is the last one that did.
    pub is_now: bool,
}

impl Column {
    pub fn is_over(&self) -> bool {
        !self.members.is_empty() && self.members.iter().all(|(_, state)| state.is_over())
    }
}

/// The phases of a run. The members of none of them come last.
pub fn columns(run: &CrewRun, members: &[&CrewMember]) -> Vec<Column> {
    let of = |keep: &dyn Fn(&CrewMember) -> bool| -> Vec<(CrewId, CrewState)> {
        let kept = members.iter().filter(|member| keep(member));
        kept.map(|m| (m.id.clone(), m.state)).collect()
    };
    let mut columns: Vec<Column> = run
        .phases
        .iter()
        .map(|phase| Column {
            title: phase.title.clone(),
            members: of(&|member| member.phase == Some(phase.index)),
            is_now: false,
        })
        .collect();
    let known = |member: &CrewMember| run.phases.iter().any(|p| member.phase == Some(p.index));
    let others = of(&|member| !known(member));
    if !others.is_empty() {
        columns.push(Column {
            title: if columns.is_empty() {
                ""
            } else {
                t!("Others", "Autres")
            }
            .to_owned(),
            members: others,
            is_now: false,
        });
    }
    if let Some(now) = now(&columns) {
        columns[now].is_now = true;
    }
    columns
}

/// Where the work is: the last phase with somebody at work, else the last one that began.
fn now(columns: &[Column]) -> Option<usize> {
    let at = |wanted: &dyn Fn(CrewState) -> bool| {
        columns
            .iter()
            .rposition(|column| column.members.iter().any(|(_, state)| wanted(*state)))
    };
    at(&|state| matches!(state, CrewState::Running | CrewState::Waiting))
        .or_else(|| at(&CrewState::is_over))
}

/// The second line of a workflow: `Review, 2 at work`, `5 finished, 1 failed`.
pub fn run_words(run: &CrewRun, members: &[&CrewMember]) -> String {
    let state = run_state(run, members);
    if state == CrewState::Waiting {
        return t!("Waits for your answer", "Attend votre réponse").to_owned();
    }
    let ended = words::ended(members.iter().map(|member| member.state));
    match state {
        CrewState::Failed => {
            return run
                .result
                .clone()
                .unwrap_or_else(|| t!("Failed", "Échec").to_owned());
        }
        CrewState::Stopped if ended.is_empty() => return t!("Stopped", "Arrêté").to_owned(),
        CrewState::Stopped => return t!(format!("Stopped, {ended}"), format!("Arrêté, {ended}")),
        CrewState::Done if ended.is_empty() => return t!("Finished", "Terminé").to_owned(),
        CrewState::Done => return ended,
        _ => {}
    }
    let columns = columns(run, members);
    let phase = columns
        .iter()
        .find(|column| column.is_now)
        .map(|column| column.title.clone())
        .filter(|title| !title.is_empty());
    let count = |wanted| members.iter().filter(|m| m.state == wanted).count();
    let counted = match (count(CrewState::Running), count(CrewState::Queued)) {
        (0, 0) => None,
        (0, waiting) => Some(t!(
            format!("{waiting} waiting"),
            format!("{waiting} en attente")
        )),
        (working, _) => Some(t!(
            format!("{working} at work"),
            format!("{working} en cours")
        )),
    };
    let parts: Vec<String> = [phase, counted].into_iter().flatten().collect();
    if parts.is_empty() {
        t!("Getting ready", "Préparation").to_owned()
    } else {
        parts.join(", ")
    }
}

/// What a member that did not begin waits for: `Starts after truth and eyes`.
pub fn after(member: &CrewMember, run: &CrewRun, members: &[&CrewMember]) -> Option<String> {
    if member.state != CrewState::Queued {
        return None;
    }
    let place = |of: Option<u32>| run.phases.iter().position(|phase| Some(phase.index) == of);
    let own = place(member.phase)?;
    let earlier: Vec<(usize, &str)> = members
        .iter()
        .filter(|other| !other.state.is_over())
        .filter_map(|other| Some((place(other.phase)?, other.title.as_str())))
        .filter(|(at, _)| *at < own)
        .collect();
    let last = earlier.iter().map(|(at, _)| *at).max()?;
    let names: Vec<&str> = earlier.iter().map(|(_, name)| *name).collect();
    let what = words::names(&names).unwrap_or_else(|| run.phases[last].title.clone());
    Some(t!(
        format!("Starts after {what}"),
        format!("Commence après {what}")
    ))
}

/// A long list of members with what can wait behind a line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fold {
    pub shown: Vec<CrewId>,
    pub finished: Vec<CrewId>,
    pub waiting: Vec<CrewId>,
}

/// Folds nothing while there is room. Whoever works, asks, failed or is `chosen` always shows.
pub fn fold(members: &[(CrewId, CrewState)], room: usize, chosen: Option<&CrewId>) -> Fold {
    let mut fold = Fold::default();
    let everybody = members.len() <= room;
    let mut next = 0;
    for (id, state) in members {
        let list = match state {
            _ if everybody || chosen == Some(id) => &mut fold.shown,
            CrewState::Done | CrewState::Stopped => &mut fold.finished,
            CrewState::Queued if next >= NEXT => &mut fold.waiting,
            CrewState::Queued => {
                next += 1;
                &mut fold.shown
            }
            _ => &mut fold.shown,
        };
        list.push(id.clone());
    }
    // A line for a single one takes the room of that one.
    for lone in [&mut fold.finished, &mut fold.waiting] {
        if lone.len() == 1 {
            fold.shown.append(lone);
        }
    }
    let place = |id: &CrewId| members.iter().position(|(other, _)| other == id);
    fold.shown.sort_by_key(place);
    fold
}

/// Where an arrow leads from the member `at` of a lane, in lanes of that many members. `None` at
/// an end. Lanes one under the other follow on from each other, but not from the first, which is
/// the list on the left.
pub fn step(
    lanes: &[usize],
    (lane, at): (usize, usize),
    key: &str,
    stacked: bool,
) -> Option<(usize, usize)> {
    let beside = |mut lanes_there: Box<dyn Iterator<Item = usize>>| {
        let lane = lanes_there.find(|lane| lanes[*lane] > 0)?;
        Some((lane, at.min(lanes[lane] - 1)))
    };
    let flows = stacked && lane > 0;
    let next = lane + 1;
    match key {
        "ArrowDown" if at + 1 < *lanes.get(lane)? => Some((lane, at + 1)),
        "ArrowDown" if flows => (next..lanes.len()).find(|l| lanes[*l] > 0).map(|l| (l, 0)),
        "ArrowUp" if at > 0 => Some((lane, at - 1)),
        "ArrowUp" if flows => {
            let above = (1..lane).rev().find(|lane| lanes[*lane] > 0)?;
            Some((above, lanes[above] - 1))
        }
        "ArrowRight" if !flows => beside(Box::new(next..lanes.len())),
        "ArrowLeft" if flows => beside(Box::new(0..1)),
        "ArrowLeft" => beside(Box::new((0..lane).rev())),
        _ => None,
    }
}

/// What to stop for everybody to stop: a workflow takes its members along.
pub fn stoppable(crew: &Crew) -> Vec<CrewId> {
    let runs: Vec<&ItemId> = crew
        .runs
        .iter()
        .filter(|run| run.can_stop)
        .map(|run| &run.row)
        .collect();
    let members = crew
        .members
        .iter()
        .filter(|member| member.can_stop && !runs.contains(&&member.id.row));
    let members = members.map(|member| member.id.clone());
    runs.iter().map(|row| job_id(row)).chain(members).collect()
}

/// What the panel shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    All,
    /// A workflow, one of its members, or a subagent.
    At(CrewId),
    /// All the work of a member.
    Work(CrewId),
}

impl Place {
    pub fn id(&self) -> Option<&CrewId> {
        match self {
            Self::All => None,
            Self::At(id) | Self::Work(id) => Some(id),
        }
    }

    /// Where going back leads.
    pub fn up(&self) -> Option<Self> {
        match self {
            Self::All => None,
            Self::At(id) if id.index.is_some() => Some(Self::At(job_id(&id.row))),
            Self::At(_) => Some(Self::All),
            Self::Work(id) => Some(Self::At(id.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CrewState::*;

    fn member(row: &str, index: Option<u32>, phase: Option<u32>, state: CrewState) -> CrewMember {
        let id = CrewId {
            row: row.into(),
            index,
        };
        let title = format!("{row}{}", index.map_or(String::new(), |n| n.to_string()));
        CrewMember {
            phase,
            state,
            ..CrewMember::new(id, title, 10)
        }
    }

    fn run(row: &str, phases: &[&str], state: CrewState) -> CrewRun {
        let phases = (0..).zip(phases).map(|(index, title)| CrewPhase {
            index,
            title: (*title).to_owned(),
        });
        CrewRun {
            phases: phases.collect(),
            state,
            ..CrewRun::new(row.into(), row, 5)
        }
    }

    fn rows(jobs: &[Job]) -> String {
        jobs.iter().map(|job| job.id.row.as_str()).collect()
    }

    #[test]
    fn what_needs_the_user_comes_first_then_the_newest_change() {
        let mut crew = Crew::default();
        for (row, state, started) in [
            ("a", Running, 20),
            ("b", Done, 90),
            ("c", Waiting, 11),
            ("d", Running, 30),
            ("e", Queued, 95),
        ] {
            let mut one = member(row, None, None, state);
            one.started_at = Some(started);
            crew.members.push(one);
        }
        assert_eq!(rows(&jobs(&crew)), "cdaeb");
        // A workflow whose member asks.
        crew.runs.push(run("r", &["x"], Running));
        crew.members.push(member("r", Some(0), Some(0), Waiting));
        assert_eq!(rows(&jobs(&crew)), "crdaeb");
        assert_eq!(jobs(&Crew::default()), []);
    }

    #[test]
    fn nobody_moves_under_the_pointer() {
        let job = |row: &str, state, ended_at: Option<Millis>| Job {
            id: job_id(&row.into()),
            is_run: false,
            state,
            changed_at: ended_at.unwrap_or(1),
            started_at: 1,
            ended_at,
        };
        let all = vec![
            job("a", Running, None),
            job("b", Running, None),
            job("z", Done, Some(3)),
        ];
        let first = listed(all, None, true, 5);
        assert_eq!(
            (rows(&first.open), rows(&first.folded)),
            ("ab".into(), "z".into())
        );
        let next = || {
            vec![
                job("c", Waiting, None),
                job("b", Running, None),
                job("a", Done, Some(4)),
                job("z", Done, Some(3)),
            ]
        };
        let held = listed(next(), Some(&first), true, 5);
        assert_eq!(
            (rows(&held.open), rows(&held.folded)),
            ("abc".into(), "z".into())
        );
        let free = listed(next(), Some(&held), false, 5);
        assert_eq!(
            (rows(&free.open), rows(&free.folded)),
            ("cb".into(), "az".into())
        );
        // It ended while the user was away.
        let away = listed(next(), None, false, 3);
        assert_eq!(
            (rows(&away.open), rows(&away.folded)),
            ("cba".into(), "z".into())
        );
        let many = (0..9)
            .map(|n| job(&n.to_string(), Done, Some(90 - n)))
            .collect();
        let many = listed(many, None, false, 0);
        assert_eq!(
            (rows(&many.open), rows(&many.folded)),
            ("012".into(), "345678".into())
        );
    }

    #[test]
    fn a_workflow_between_two_members_still_counts() {
        let mut crew = Crew::default();
        assert_eq!(counts(&crew), Counts::default());
        crew.runs = vec![run("r", &[], Running), run("s", &[], Done)];
        let of = |work, wait, need| Counts { work, wait, need };
        assert_eq!(counts(&crew), of(1, 0, 0));
        crew.members = vec![
            member("r", Some(0), None, Running),
            member("r", Some(1), None, Queued),
            member("a", None, None, Waiting),
            member("s", Some(0), None, Done),
        ];
        assert_eq!(counts(&crew), of(1, 1, 1));
    }

    #[test]
    fn a_run_has_its_phases_even_the_empty_ones() {
        let run = run("r", &["Make", "Review", "Finish"], Running);
        let members = [
            member("r", Some(0), Some(0), Done),
            member("r", Some(1), Some(1), Running),
            member("r", Some(2), None, Queued),
        ];
        let all: Vec<&CrewMember> = members.iter().collect();
        let got = columns(&run, &all);
        let shape: Vec<_> = got
            .iter()
            .map(|c| (c.title.as_str(), c.members.len(), c.is_now, c.is_over()))
            .collect();
        let expected = [
            ("Make", 1, false, true),
            ("Review", 1, true, false),
            ("Finish", 0, false, false),
            ("Others", 1, false, false),
        ];
        assert_eq!(shape, expected);
        let bare = super::tests::run("r", &[], Running);
        assert_eq!(columns(&bare, &all)[0].title, "");
        assert_eq!(columns(&bare, &[]), []);
    }

    #[test]
    fn a_workflow_says_where_it_is() {
        let mut run = run("r", &["Make", "Review"], Running);
        let say = |run: &CrewRun, members: &[CrewMember]| {
            run_words(run, &members.iter().collect::<Vec<_>>())
        };
        assert_eq!(say(&run, &[]), "Getting ready");
        let mut members = vec![
            member("r", Some(0), Some(0), Done),
            member("r", Some(1), Some(1), Running),
            member("r", Some(2), Some(1), Running),
        ];
        assert_eq!(say(&run, &members), "Review, 2 at work");
        members[1].state = Waiting;
        assert_eq!(say(&run, &members), "Waits for your answer");
        members[1].state = Failed;
        members[2].state = Stopped;
        run.state = Stopped;
        let expected = "Stopped, 1 finished, 1 failed, 1 stopped";
        assert_eq!(say(&run, &members), expected);
        run.state = Failed;
        run.result = Some("Out of memory".into());
        assert_eq!(say(&run, &members), "Out of memory");
    }

    #[test]
    fn a_waiting_member_names_what_comes_before() {
        let run = run("r", &["Make", "Review", "Finish"], Running);
        let mut members = vec![
            member("r", Some(0), Some(0), Done),
            member("r", Some(1), Some(1), Running),
            member("r", Some(2), Some(1), Queued),
            member("r", Some(3), Some(2), Queued),
        ];
        let say = |members: &[CrewMember], at: usize| {
            after(&members[at], &run, &members.iter().collect::<Vec<_>>())
        };
        assert_eq!(say(&members, 3).as_deref(), Some("Starts after r1 and r2"));
        assert_eq!(say(&members, 2), None);
        assert_eq!(say(&members, 1), None);
        members.push(member("r", Some(4), Some(1), Queued));
        assert_eq!(say(&members, 3).as_deref(), Some("Starts after Review"));
        members[3].phase = None;
        assert_eq!(say(&members, 3), None);
    }

    #[test]
    fn a_large_phase_keeps_in_sight_who_matters() {
        let id = |n: u32| CrewId {
            row: "r".into(),
            index: Some(n),
        };
        let all = |count: u32, state: &dyn Fn(u32) -> CrewState| -> Vec<_> {
            (0..count).map(|n| (id(n), state(n))).collect()
        };
        let few = all(ROOM as u32, &|_| Done);
        assert_eq!(fold(&few, ROOM, None).shown.len(), ROOM);
        let many = all(170, &|n| match n {
            0..100 => Done,
            100 => Failed,
            101..111 => Running,
            _ => Queued,
        });
        let folded = fold(&many, ROOM, Some(&id(3)));
        assert_eq!(folded.shown.len(), 1 + 1 + 10 + NEXT);
        assert_eq!(folded.shown[..2], [id(3), id(100)]);
        assert_eq!((folded.finished.len(), folded.waiting.len()), (99, 57));
        // One alone is not worth a line.
        let one = all(8, &|n| if n == 4 { Done } else { Running });
        let one = fold(&one, ROOM, None);
        assert_eq!((one.shown.len(), one.shown[4].clone()), (8, id(4)));
        assert_eq!(fold(&[], ROOM, None), Fold::default());
    }

    #[test]
    fn the_one_that_asks_is_opened_first() {
        let mut members = [
            member("r", Some(0), None, Done),
            member("r", Some(1), None, Running),
            member("r", Some(2), None, Running),
        ];
        members[1].started_at = Some(50);
        let lead = |members: &[CrewMember]| {
            super::lead(&members.iter().collect::<Vec<_>>()).and_then(|id| id.index)
        };
        assert_eq!(lead(&members), Some(1));
        members[0].state = Waiting;
        assert_eq!(lead(&members), Some(0));
        assert_eq!(lead(&[]), None);
    }

    #[test]
    fn arrows_go_through_lanes() {
        let lanes = [3, 2, 0, 4];
        let go = |from, key, stacked| step(&lanes, from, key, stacked);
        assert_eq!(go((0, 1), "ArrowDown", false), Some((0, 2)));
        assert_eq!(go((0, 2), "ArrowDown", true), None);
        assert_eq!(go((0, 0), "ArrowUp", true), None);
        assert_eq!(go((0, 2), "ArrowRight", false), Some((1, 1)));
        assert_eq!(go((1, 1), "ArrowRight", false), Some((3, 1)));
        assert_eq!(go((3, 3), "ArrowLeft", false), Some((1, 1)));
        assert_eq!(go((3, 3), "ArrowRight", false), None);
        assert_eq!(go((1, 1), "ArrowDown", true), Some((3, 0)));
        assert_eq!(go((3, 0), "ArrowUp", true), Some((1, 1)));
        assert_eq!(go((1, 0), "ArrowUp", true), None);
        assert_eq!(go((3, 1), "ArrowLeft", true), Some((0, 1)));
        assert_eq!(step(&[], (0, 0), "ArrowDown", false), None);
        assert_eq!(step(&[0], (0, 0), "ArrowRight", false), None);
    }

    #[test]
    fn stopping_everybody_asks_once_for_each_workflow() {
        let mut crew = Crew {
            runs: vec![run("r", &[], Running), run("s", &[], Running)],
            members: vec![
                member("r", Some(0), None, Running),
                member("s", Some(0), None, Running),
                member("a", None, None, Running),
                member("b", None, None, Running),
            ],
        };
        crew.runs[0].can_stop = true;
        for at in [0, 1, 2] {
            crew.members[at].can_stop = true;
        }
        let ids: Vec<_> = stoppable(&crew)
            .into_iter()
            .map(|id| (id.row.to_string(), id.index))
            .collect();
        let expected = [("r", None), ("s", Some(0)), ("a", None)];
        assert_eq!(ids, expected.map(|(row, index)| (row.to_owned(), index)));
    }

    #[test]
    fn going_back_leads_to_everybody() {
        let id = CrewId {
            row: "r".into(),
            index: Some(3),
        };
        let mut place = Place::Work(id.clone());
        let mut way = Vec::new();
        while let Some(up) = place.up() {
            way.push(up.clone());
            place = up;
        }
        let expected = [Place::At(id), Place::At(job_id(&"r".into())), Place::All];
        assert_eq!(way, expected);
    }
}
