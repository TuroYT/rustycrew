//! What was picked in a question card, apart from how it looks.

use rustycrew_proto::Question;
use std::collections::{BTreeMap, BTreeSet};

/// The answer to one question so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub chosen: BTreeSet<usize>,
    /// Typed instead of, or besides, the options.
    pub other: String,
}

impl Picked {
    /// Presses an option. A single choice replaces what was typed too.
    pub fn toggle(&mut self, option: usize, multiple: bool) {
        if !multiple {
            self.chosen = BTreeSet::from([option]);
            self.other.clear();
        } else if !self.chosen.remove(&option) {
            self.chosen.insert(option);
        }
    }

    /// Types something else. With a single choice, it is the answer.
    pub fn write(&mut self, text: String, multiple: bool) {
        if !multiple && !text.trim().is_empty() {
            self.chosen.clear();
        }
        self.other = text;
    }

    fn values(&self, question: &Question) -> Vec<String> {
        let options = self
            .chosen
            .iter()
            .filter_map(|at| question.options.get(*at));
        let mut values: Vec<String> = options.map(|option| option.label.clone()).collect();
        let other = self.other.trim();
        if !other.is_empty() {
            values.push(other.to_owned());
        }
        values
    }

    pub fn is_answer(&self, question: &Question) -> bool {
        !self.values(question).is_empty()
    }
}

/// Everything picked, by question.
pub fn answers(questions: &[Question], picked: &[Picked]) -> BTreeMap<String, Vec<String>> {
    questions
        .iter()
        .zip(picked)
        .map(|(question, picked)| (question.id.clone(), picked.values(question)))
        .collect()
}

/// What the free field of a question holds when it is shown again.
pub fn start_of(picked: &[Picked], at: usize) -> String {
    picked
        .get(at)
        .map(|picked| picked.other.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::QuestionOption;

    fn question(multiple: bool) -> Question {
        Question {
            id: "q".into(),
            header: String::new(),
            text: "Où ?".into(),
            options: ["Ici", "Là"]
                .map(|label| QuestionOption {
                    label: label.into(),
                    description: String::new(),
                })
                .to_vec(),
            multiple,
            allow_other: true,
        }
    }

    #[test]
    fn a_single_choice_keeps_the_last_thing_said() {
        let (question, mut picked) = (question(false), Picked::default());
        assert!(!picked.is_answer(&question));
        picked.toggle(0, false);
        picked.toggle(1, false);
        assert_eq!(picked.values(&question), ["Là"]);
        picked.write(" été ".into(), false);
        assert_eq!(picked.values(&question), ["été"]);
        picked.toggle(0, false);
        assert_eq!(picked.values(&question), ["Ici"]);
        // Clearing the field does not clear the option.
        picked.write("  ".into(), false);
        assert_eq!(picked.values(&question), ["Ici"]);
    }

    #[test]
    fn several_choices_add_up() {
        let (question, mut picked) = (question(true), Picked::default());
        picked.toggle(1, true);
        picked.toggle(0, true);
        picked.write("🦀".into(), true);
        assert_eq!(picked.values(&question), ["Ici", "Là", "🦀"]);
        picked.toggle(1, true);
        assert_eq!(answers(&[question], &[picked])["q"], ["Ici", "🦀"]);
    }

    #[test]
    fn options_that_do_not_exist_are_left_out() {
        let mut picked = Picked::default();
        picked.toggle(7, true);
        assert!(!picked.is_answer(&question(true)));
        assert_eq!(start_of(&[picked], 3), "");
    }
}
