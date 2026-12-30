//! The reasoning level of a model: which one is in force, the next one up or down, and how
//! the button of the model shows it. Styles: `styles/composer.css`.

use crate::prefs::EffortDisplay;
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::EffortInfo;

/// Levels that are no step of a scale keep their name.
const NAMED: [&str; 6] = ["max", "ultra", "persistent", "default", "auto", ""];
const OFF: [&str; 2] = ["off", "none"];
/// More bars than this do not fit the height in whole pixels.
const MAX_BARS: usize = 7;

/// What stands next to the name of the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    Word(String),
    Bars { count: usize, filled: usize },
}

/// The level a turn runs with: the one chosen if the model has it, else its default.
pub fn current<'a>(efforts: &'a [EffortInfo], chosen: Option<&str>) -> Option<&'a EffortInfo> {
    let own = efforts.iter().find(|effort| Some(&*effort.id) == chosen);
    own.or_else(|| efforts.iter().find(|effort| effort.default))
}

/// The levels to choose from. Where the agent does not say which one it uses by itself, to
/// leave that to it is one more choice, with an empty id.
pub fn choices(mut efforts: Vec<EffortInfo>) -> Vec<EffortInfo> {
    if !efforts.is_empty() && !efforts.iter().any(|effort| effort.default) {
        let own = EffortInfo {
            label: common::DEFAULT.get().to_owned(),
            description: Some(t!("The agent decides", "L’agent décide").to_owned()),
            default: true,
            ..EffortInfo::new("")
        };
        efforts.insert(0, own);
    }
    efforts
}

/// The level `by` steps away. `None` at the ends, and for a model without levels.
pub fn shift(efforts: &[EffortInfo], chosen: Option<&str>, by: isize) -> Option<String> {
    let at = match current(efforts, chosen) {
        Some(now) => efforts.iter().position(|effort| effort.id == now.id)?,
        // Nobody knows where the agent stands: start from the end one moves away from.
        None if by > 0 => return efforts.first().map(|effort| effort.id.clone()),
        None => return efforts.last().map(|effort| effort.id.clone()),
    };
    let next = at.checked_add_signed(by)?;
    efforts.get(next).map(|effort| effort.id.clone())
}

pub fn mark(efforts: &[EffortInfo], chosen: Option<&str>, display: EffortDisplay) -> Option<Mark> {
    let now = current(efforts, chosen)?;
    let bars = match display {
        EffortDisplay::Bars => bars(efforts, &now.id),
        EffortDisplay::Word => None,
    };
    Some(bars.unwrap_or_else(|| Mark::Word(now.label.clone())))
}

/// One bar for each ordinary level, an "off" level being none of them filled.
fn bars(efforts: &[EffortInfo], now: &str) -> Option<Mark> {
    let mut steps: Vec<&str> = efforts
        .iter()
        .map(|effort| effort.id.as_str())
        .filter(|id| !NAMED.contains(id))
        .collect();
    if !(2..=MAX_BARS).contains(&steps.len()) {
        return None;
    }
    // Some agents list their levels from high to low.
    if steps.last().is_some_and(|last| OFF.contains(last)) {
        steps.reverse();
    }
    let has_off = steps.first().is_some_and(|first| OFF.contains(first));
    let at = steps.iter().position(|id| *id == now)?;
    Some(Mark::Bars {
        count: steps.len() - usize::from(has_off),
        filled: at + usize::from(!has_off),
    })
}

/// Heights that rise by one whole step, from about half of `highest` up to it.
fn heights(count: usize, highest: usize) -> Vec<usize> {
    let gaps = count.saturating_sub(1).max(1);
    let step = ((highest + gaps) / (2 * gaps)).max(1);
    (0..count)
        .map(|at| highest.saturating_sub((count - 1 - at) * step).max(1))
        .collect()
}

/// The box is 14 pixels high and the bars stop 2 above its bottom, on the line of the text.
#[component]
pub fn EffortBars(count: usize, filled: usize) -> impl IntoView {
    const HIGHEST: usize = 12;
    let width = (4 * count).saturating_sub(2);
    view! {
        <svg class="effort-bars" width=width height="14" viewBox=format!("0 0 {width} 14") aria-hidden="true">
            {heights(count, HIGHEST).into_iter().enumerate().map(|(at, height)| view! {
                <rect
                    x=4 * at y=HIGHEST - height width="2" height=height
                    opacity=if at < filled { "1" } else { "0.4" }
                />
            }).collect_view()}
        </svg>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(ids: &[&str], default: &str) -> Vec<EffortInfo> {
        ids.iter()
            .map(|id| EffortInfo {
                default: *id == default,
                ..EffortInfo::new(*id)
            })
            .collect()
    }

    #[test]
    fn the_default_level_stands_in_for_none() {
        let efforts = levels(&["low", "medium", "high"], "medium");
        assert_eq!(current(&efforts, None).unwrap().id, "medium");
        assert_eq!(current(&efforts, Some("high")).unwrap().id, "high");
        assert_eq!(current(&efforts, Some("gone")).unwrap().id, "medium");
        assert!(current(&levels(&["low"], ""), None).is_none());
        assert!(current(&[], None).is_none());
    }

    #[test]
    fn no_choice_is_a_choice_when_nobody_knows_the_default() {
        let ids = |efforts: Vec<EffortInfo>| -> Vec<String> {
            choices(efforts).into_iter().map(|e| e.id).collect()
        };
        assert_eq!(ids(levels(&["low", "high"], "")), ["", "low", "high"]);
        assert_eq!(ids(levels(&["low", "high"], "high")), ["low", "high"]);
        assert!(ids(Vec::new()).is_empty());
        let open = choices(levels(&["low", "high"], ""));
        assert_eq!(current(&open, None).unwrap().label, "Default");
        assert_eq!(current(&open, Some("high")).unwrap().id, "high");
    }

    #[test]
    fn a_level_goes_up_and_down_and_stops_at_the_ends() {
        let efforts = levels(&["low", "medium", "high"], "medium");
        assert_eq!(shift(&efforts, None, 1).as_deref(), Some("high"));
        assert_eq!(shift(&efforts, None, -1).as_deref(), Some("low"));
        assert_eq!(shift(&efforts, Some("high"), 1), None);
        assert_eq!(shift(&efforts, Some("low"), -1), None);
        let unknown = levels(&["low", "high"], "");
        assert_eq!(shift(&unknown, None, 1).as_deref(), Some("low"));
        assert_eq!(shift(&unknown, None, -1).as_deref(), Some("high"));
        assert_eq!(shift(&[], None, 1), None);
    }

    #[test]
    fn bars_count_the_ordinary_levels() {
        let of = |ids: &[&str], now: &str| {
            mark(&levels(ids, ""), Some(now), EffortDisplay::Bars).unwrap()
        };
        let bars = |count, filled| Mark::Bars { count, filled };
        assert_eq!(of(&["low", "medium", "high"], "medium"), bars(3, 2));
        assert_eq!(of(&["none", "low", "high"], "none"), bars(2, 0));
        assert_eq!(of(&["high", "low", "off"], "high"), bars(2, 2));
        // A level off the scale says its name, and so does a scale of one.
        assert_eq!(of(&["low", "high", "max"], "max"), Mark::Word("Max".into()));
        assert_eq!(of(&["low"], "low"), Mark::Word("Low".into()));
        let many = ["a", "b", "c", "d", "e", "f", "g", "h"];
        assert_eq!(of(&many[..7], "a"), bars(7, 1));
        assert_eq!(of(&many, "a"), Mark::Word("A".into()));
        assert_eq!(
            mark(&levels(&["low", "high"], "low"), None, EffortDisplay::Word),
            Some(Mark::Word("Low".into()))
        );
    }

    #[test]
    fn bars_rise_by_the_same_step_and_never_vanish() {
        assert_eq!(heights(3, 12), [6, 9, 12]);
        assert_eq!(heights(2, 12), [6, 12]);
        assert_eq!(heights(1, 12), [12]);
        assert_eq!(heights(7, 12), [6, 7, 8, 9, 10, 11, 12]);
        assert!(heights(0, 12).is_empty());
    }
}
