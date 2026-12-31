//! How terminals share a view: groups of up to four side by side or stacked, one group
//! on screen at a time.

use crate::ui::Icon;
use rustycrew_i18n::t;
use rustycrew_proto::TerminalId;
use serde::{Deserialize, Serialize};

/// Terminals one group holds at most.
pub const MOST: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    #[default]
    SideBySide,
    Stacked,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Group {
    pub ids: Vec<TerminalId>,
    #[serde(default)]
    pub split: Split,
}

impl Group {
    pub fn single(id: TerminalId) -> Self {
        Self {
            ids: vec![id],
            split: Split::default(),
        }
    }

    pub fn label(&self) -> &'static str {
        match (self.ids.len(), self.split) {
            (0 | 1, _) => t!("Single", "Seul"),
            (_, Split::SideBySide) => t!("Side by side", "Côte à côte"),
            (_, Split::Stacked) => t!("Stacked", "Empilés"),
        }
    }

    pub fn icon(&self) -> Icon {
        match (self.ids.len(), self.split) {
            (0 | 1, _) => Icon::Square,
            (_, Split::SideBySide) => Icon::SquareSplitHorizontal,
            (_, Split::Stacked) => Icon::SquareSplitVertical,
        }
    }
}

/// The groups of one view, remembered on this device. Terminals may be gone since, and
/// others may have come: [`Layout::arranged`] tells what to show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub groups: Vec<Group>,
    /// The terminal used last.
    pub active: Option<TerminalId>,
}

impl Layout {
    /// The layout of the terminals there are: each in one group, in the order of `live`.
    /// The newest is active when the one used last is gone.
    pub fn arranged(&self, live: &[TerminalId]) -> Self {
        let mut placed: Vec<&TerminalId> = Vec::new();
        let mut groups: Vec<Group> = Vec::new();
        for group in &self.groups {
            let mut ids = Vec::new();
            for id in &group.ids {
                if live.contains(id) && !placed.contains(&id) {
                    placed.push(id);
                    ids.push(id.clone());
                }
            }
            if !ids.is_empty() {
                let split = group.split;
                groups.push(Group { ids, split });
            }
        }
        let alone = live.iter().filter(|id| !placed.contains(id));
        groups.extend(alone.map(|id| Group::single(id.clone())));
        groups.sort_by_key(|group| {
            let first = |id| live.iter().position(|other| other == id);
            group.ids.iter().filter_map(first).min()
        });
        let active = self.active.as_ref().filter(|id| live.contains(id));
        Self {
            groups,
            active: active.or(live.last()).cloned(),
        }
    }

    /// The group on screen.
    pub fn shown(&self) -> Option<&Group> {
        let active = self.active.as_ref()?;
        self.groups.iter().find(|group| group.ids.contains(active))
    }

    pub fn is_full(&self) -> bool {
        self.shown().is_some_and(|group| group.ids.len() >= MOST)
    }

    /// Shows a new terminal, in a group of its own.
    pub fn add(&mut self, id: TerminalId) {
        self.active = Some(id.clone());
        self.groups.push(Group::single(id));
    }

    /// Shows a new terminal right after the active one, in the same group.
    pub fn split(&mut self, id: TerminalId, split: Split) {
        let active = self.active.clone();
        let place = self.groups.iter_mut().find_map(|group| {
            let at = group
                .ids
                .iter()
                .position(|id| Some(id) == active.as_ref())?;
            Some((group, at)).filter(|(group, _)| group.ids.len() < MOST)
        });
        let Some((group, at)) = place else {
            return self.add(id);
        };
        group.ids.insert(at + 1, id.clone());
        group.split = split;
        self.active = Some(id);
    }

    /// Puts a terminal in the place of another one.
    pub fn replace(&mut self, old: &TerminalId, new: &TerminalId) {
        let ids = self.groups.iter_mut().flat_map(|group| &mut group.ids);
        for id in ids.chain(&mut self.active) {
            if id == old {
                *id = new.clone();
            }
        }
    }

    /// Takes a terminal away. Its neighbour, in the group if it has one, becomes active.
    pub fn remove(&mut self, id: &TerminalId) {
        if self.active.as_ref() == Some(id) {
            let in_group = self.shown().map(|group| neighbour(&group.ids, id));
            self.active = in_group.flatten().or_else(|| neighbour(&self.order(), id));
        }
        for group in &mut self.groups {
            group.ids.retain(|other| other != id);
        }
        self.groups.retain(|group| !group.ids.is_empty());
    }

    /// Every terminal, group after group.
    pub fn order(&self) -> Vec<TerminalId> {
        let ids = self.groups.iter().flat_map(|group| &group.ids);
        ids.cloned().collect()
    }

    /// Goes to the next terminal, or the previous one, going round.
    pub fn step(&mut self, step: isize) {
        let order = self.order();
        let at = order.iter().position(|id| Some(id) == self.active.as_ref());
        if let Some(at) = at {
            let next = (at as isize + step).rem_euclid(order.len() as isize);
            self.active = Some(order[next as usize].clone());
        }
    }
}

/// The one after, or else the one before.
fn neighbour(ids: &[TerminalId], id: &TerminalId) -> Option<TerminalId> {
    let at = ids.iter().position(|other| other == id)?;
    let next = ids.get(at + 1).or_else(|| ids.get(at.checked_sub(1)?));
    next.cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &str) -> Vec<TerminalId> {
        names.chars().map(|c| c.to_string().into()).collect()
    }

    /// Groups written `ab c`, with the active one named after.
    fn layout(groups: &str, active: &str) -> Layout {
        Layout {
            groups: groups
                .split_whitespace()
                .map(|names| Group {
                    ids: ids(names),
                    split: Split::SideBySide,
                })
                .collect(),
            active: (!active.is_empty()).then(|| active.into()),
        }
    }

    fn text(layout: &Layout) -> String {
        let groups = layout.groups.iter().map(|group| {
            let names = group.ids.iter().map(ToString::to_string);
            names.collect::<String>()
        });
        let active = layout.active.as_ref().map(ToString::to_string);
        let groups = groups.collect::<Vec<_>>().join(" ");
        format!("{groups}/{}", active.unwrap_or_default())
    }

    #[test]
    fn a_layout_follows_the_terminals_there_are() {
        let arranged = |groups, active, live| text(&layout(groups, active).arranged(&ids(live)));
        assert_eq!(arranged("", "", ""), "/");
        assert_eq!(arranged("", "", "a"), "a/a");
        assert_eq!(arranged("ab c", "a", "abc"), "ab c/a");
        // One is gone, another came, and the active one with it.
        assert_eq!(arranged("ab c", "c", "abd"), "ab d/d");
        // Never twice, whatever was written down.
        assert_eq!(arranged("aa ab", "b", "ab"), "a b/b");
        assert_eq!(arranged("c ab", "", "abc"), "ab c/c");
    }

    #[test]
    fn a_split_goes_next_to_the_active_one() {
        let mut one = layout("ab", "a");
        one.split("x".into(), Split::Stacked);
        assert_eq!(text(&one), "axb/x");
        assert_eq!(one.groups[0].split, Split::Stacked);
        // The group is full: the next one gets its own.
        let mut full = layout("abcd", "b");
        assert!(full.is_full());
        full.split("x".into(), Split::Stacked);
        assert_eq!(text(&full), "abcd x/x");
        assert_eq!(full.groups[0].split, Split::SideBySide);
        let mut none = Layout::default();
        none.split("x".into(), Split::Stacked);
        assert_eq!(text(&none), "x/x");
    }

    #[test]
    fn closing_goes_to_the_neighbour() {
        let after = |groups, active, closed: &str| {
            let mut layout = layout(groups, active);
            layout.remove(&closed.into());
            text(&layout)
        };
        assert_eq!(after("ab c", "a", "a"), "b c/b");
        assert_eq!(after("ab c", "b", "b"), "a c/a");
        assert_eq!(after("ab c", "c", "c"), "ab/b");
        assert_eq!(after("ab c", "a", "c"), "ab/a");
        assert_eq!(after("a", "a", "a"), "/");
        assert_eq!(after("a", "a", "gone"), "a/a");
    }

    #[test]
    fn steps_go_round_across_groups() {
        let mut all = layout("ab c", "b");
        all.step(1);
        assert_eq!(text(&all), "ab c/c");
        all.step(1);
        assert_eq!(text(&all), "ab c/a");
        all.step(-1);
        assert_eq!(text(&all), "ab c/c");
        let mut none = Layout::default();
        none.step(1);
        assert_eq!(text(&none), "/");
    }

    #[test]
    fn a_restarted_terminal_keeps_its_place() {
        let mut all = layout("ab c", "b");
        all.replace(&"b".into(), &"x".into());
        assert_eq!(text(&all), "ax c/x");
    }
}
