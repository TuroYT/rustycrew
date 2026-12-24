//! What a thread's agent may do to other threads through the tools.
//!
//! The ceiling is the thread's own permission mode: an agent never starts, steers or
//! schedules anything that may do more than it may, and never answers an approval.

use super::ToolError;
use rustycrew_proto::*;
use std::collections::HashMap;

/// Levels of delegation below a thread the user started.
pub const MAX_DEPTH: usize = 3;
/// Children of one thread that may work at the same time.
pub const MAX_LIVE_CHILDREN: usize = 8;

/// Position from the most careful mode to the freest.
pub fn rank(mode: PermissionMode) -> usize {
    PermissionMode::ALL
        .iter()
        .position(|known| *known == mode)
        .unwrap_or(0)
}

/// The mode a new thread or schedule gets: the one asked for, never above `own`.
pub fn mode_for(
    own: PermissionMode,
    wanted: Option<PermissionMode>,
) -> Result<PermissionMode, ToolError> {
    let Some(wanted) = wanted else {
        return Ok(own);
    };
    if rank(wanted) > rank(own) {
        return Err(ToolError::new(format!(
            "The mode “{}” gives more rights than this thread has (“{}”). Ask for “{}” or less.",
            wanted.label(),
            own.label(),
            own.label()
        )));
    }
    Ok(wanted)
}

/// Whether the agent of a thread with `own` mode may message or stop `target`.
pub fn may_act_on(own: PermissionMode, target: &Thread) -> Result<(), ToolError> {
    if target.archived_at.is_some() {
        return Err(ToolError::new(
            "This thread is archived. It can only be restored by a person.",
        ));
    }
    if rank(target.config.mode) > rank(own) {
        return Err(ToolError::new(format!(
            "This thread works in the mode “{}”, which gives more rights than yours (“{}”), so you cannot steer it.",
            target.config.mode.label(),
            own.label()
        )));
    }
    Ok(())
}

/// How many threads of delegation lie above `thread`. A thread a person started is 0.
pub fn depth(thread: &Thread, all: &HashMap<&ThreadId, &Thread>) -> usize {
    let mut depth = 0;
    let mut current = thread;
    // A cycle cannot be made, but a damaged store must not loop forever.
    while depth <= MAX_DEPTH + 8 {
        let parent = current
            .origin
            .as_ref()
            .filter(|origin| origin.kind == OriginKind::Delegate)
            .and_then(|origin| origin.thread_id.as_ref())
            .and_then(|id| all.get(id));
        match parent {
            Some(parent) => {
                depth += 1;
                current = parent;
            }
            None => break,
        }
    }
    depth
}

pub fn is_child_of(thread: &Thread, parent: &ThreadId) -> bool {
    thread.origin.as_ref().is_some_and(|origin| {
        origin.kind == OriginKind::Delegate && origin.thread_id.as_ref() == Some(parent)
    })
}

/// Children of `parent` that are not done: working or waiting for a person.
pub fn live_children(all: &[Thread], parent: &ThreadId) -> usize {
    all.iter()
        .filter(|thread| thread.archived_at.is_none() && is_child_of(thread, parent))
        .filter(|thread| thread.status.is_busy())
        .count()
}

/// Whether `parent` may start one more thread below itself.
pub fn may_start_child(parent: &Thread, all: &[Thread]) -> Result<(), ToolError> {
    let by_id: HashMap<&ThreadId, &Thread> =
        all.iter().map(|thread| (&thread.id, thread)).collect();
    if depth(parent, &by_id) + 1 > MAX_DEPTH {
        return Err(ToolError::new(format!(
            "Tasks can be handed down {MAX_DEPTH} levels at most, and this thread is already at the lowest one. Do the work yourself."
        )));
    }
    let live = live_children(all, &parent.id);
    if live >= MAX_LIVE_CHILDREN {
        return Err(ToolError::new(format!(
            "{live} threads started by this one are still working, and {MAX_LIVE_CHILDREN} is the most. Wait for some of them (thread_wait) before starting more."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::fixtures::thread;
    use PermissionMode::*;
    use ThreadStatus::*;

    #[test]
    fn a_mode_is_never_raised() {
        assert_eq!(mode_for(AcceptEdits, None).unwrap(), AcceptEdits);
        assert_eq!(mode_for(AcceptEdits, Some(Supervised)).unwrap(), Supervised);
        assert_eq!(
            mode_for(AcceptEdits, Some(AcceptEdits)).unwrap(),
            AcceptEdits
        );
        for wanted in [Auto, FullAccess] {
            let error = mode_for(AcceptEdits, Some(wanted)).unwrap_err();
            assert!(error.0.contains("more rights"), "{}", error.0);
        }
        assert!(mode_for(Supervised, Some(FullAccess)).is_err());
        assert!(mode_for(FullAccess, Some(Supervised)).is_ok());
    }

    #[test]
    fn only_threads_up_to_the_own_mode_can_be_steered() {
        let target = |mode| thread("t", None, Idle, mode);
        assert!(may_act_on(Auto, &target(Supervised)).is_ok());
        assert!(may_act_on(Auto, &target(Auto)).is_ok());
        assert!(may_act_on(Auto, &target(FullAccess)).is_err());
        let mut archived = target(Supervised);
        archived.archived_at = Some(1);
        assert!(
            may_act_on(FullAccess, &archived)
                .unwrap_err()
                .0
                .contains("archived")
        );
    }

    #[test]
    fn depth_counts_the_levels_above() {
        let all = [
            thread("a", None, Idle, Auto),
            thread("b", Some("a"), Idle, Auto),
            thread("c", Some("b"), Idle, Auto),
            thread("d", Some("c"), Idle, Auto),
        ];
        let by_id: HashMap<_, _> = all.iter().map(|t| (&t.id, t)).collect();
        let depths: Vec<_> = all.iter().map(|t| depth(t, &by_id)).collect();
        assert_eq!(depths, [0, 1, 2, 3]);
        // A parent that is gone ends the chain.
        let orphan = thread("o", Some("gone"), Idle, Auto);
        assert_eq!(depth(&orphan, &by_id), 0);
    }

    #[test]
    fn delegation_stops_at_three_levels() {
        let all = vec![
            thread("a", None, Running, Auto),
            thread("b", Some("a"), Running, Auto),
            thread("c", Some("b"), Running, Auto),
            thread("d", Some("c"), Running, Auto),
        ];
        assert!(may_start_child(&all[0], &all).is_ok());
        assert!(may_start_child(&all[2], &all).is_ok());
        let error = may_start_child(&all[3], &all).unwrap_err();
        assert!(error.0.contains("3 levels"), "{}", error.0);
    }

    #[test]
    fn eight_live_children_are_the_most() {
        let mut all = vec![thread("p", None, Running, Auto)];
        for n in 0..7 {
            all.push(thread(&format!("c{n}"), Some("p"), Running, Auto));
        }
        assert!(may_start_child(&all[0], &all).is_ok());
        all.push(thread("c7", Some("p"), NeedsApproval, Auto));
        assert!(
            may_start_child(&all[0], &all)
                .unwrap_err()
                .0
                .contains("most")
        );
        // Finished children do not count, and neither do archived or foreign ones.
        all[1].status = Idle;
        all[2].status = Failed;
        assert!(may_start_child(&all[0], &all).is_ok());
        all[3].archived_at = Some(5);
        assert_eq!(live_children(&all, &"p".into()), 5);
        all.push(thread("x", Some("other"), Running, Auto));
        assert_eq!(live_children(&all, &"p".into()), 5);
    }

    #[test]
    fn a_broken_chain_cannot_loop() {
        let a = thread("a", Some("b"), Idle, Auto);
        let b = thread("b", Some("a"), Idle, Auto);
        let by_id: HashMap<_, _> = [(&a.id, &a), (&b.id, &b)].into_iter().collect();
        assert!(depth(&a, &by_id) > MAX_DEPTH);
    }
}
