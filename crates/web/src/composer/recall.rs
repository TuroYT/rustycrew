//! Walking back through earlier messages with the arrow keys, as a shell does.

/// The texts to walk through, oldest first, without blanks or neighbouring repeats.
pub fn history<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in texts {
        if !text.trim().is_empty() && out.last().is_none_or(|last| last != text) {
            out.push(text.to_owned());
        }
    }
    out
}

/// Where the walk is. Starts when an arrow key is pressed in an empty field, and ends
/// as soon as the text no longer is what the walk put there: it is a draft then.
#[derive(Debug, Default)]
pub struct Recall {
    at: Option<usize>,
    /// What was in the field before the walk, put back when it comes back to the end.
    stash: String,
    /// What the walk put in the field.
    shown: String,
}

impl Recall {
    /// Whether the field holds a recalled message that was not edited.
    pub fn is_walking(&self, current: &str) -> bool {
        self.at.is_some() && current == self.shown
    }

    /// Forgets the walk, for when the text was edited or sent.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The next older message, if the field allows a walk and there is one.
    pub fn older(&mut self, entries: &[String], current: &str) -> Option<String> {
        let next = match self.at {
            Some(_) if !self.is_walking(current) || entries.is_empty() => {
                self.reset();
                return None;
            }
            Some(0) => return None,
            Some(at) => at.min(entries.len()) - 1,
            None if current.trim().is_empty() && !entries.is_empty() => {
                current.clone_into(&mut self.stash);
                entries.len() - 1
            }
            None => return None,
        };
        self.show(entries, next)
    }

    /// The next newer message, or what the field held before the walk.
    pub fn newer(&mut self, entries: &[String], current: &str) -> Option<String> {
        let at = self.at?;
        if !self.is_walking(current) {
            self.reset();
            return None;
        }
        if at + 1 < entries.len() {
            return self.show(entries, at + 1);
        }
        let back = std::mem::take(&mut self.stash);
        self.reset();
        Some(back)
    }

    fn show(&mut self, entries: &[String], at: usize) -> Option<String> {
        let text = entries.get(at)?.clone();
        self.at = Some(at);
        self.shown.clone_from(&text);
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(texts: &[&str]) -> Vec<String> {
        history(texts.iter().copied())
    }

    #[test]
    fn history_skips_blanks_and_repeats() {
        assert_eq!(entries(&["a", "", "  ", "a", "b", "a"]), ["a", "b", "a"]);
        assert!(entries(&[]).is_empty());
    }

    #[test]
    fn walking_back_and_forth_ends_on_the_empty_draft() {
        let all = entries(&["one", "two", "three"]);
        let mut walk = Recall::default();
        assert_eq!(walk.older(&all, ""), Some("three".into()));
        assert_eq!(walk.older(&all, "three"), Some("two".into()));
        assert_eq!(walk.older(&all, "two"), Some("one".into()));
        // At the oldest message it stays.
        assert_eq!(walk.older(&all, "one"), None);
        assert_eq!(walk.newer(&all, "one"), Some("two".into()));
        assert_eq!(walk.newer(&all, "two"), Some("three".into()));
        assert_eq!(walk.newer(&all, "three"), Some(String::new()));
        assert!(!walk.is_walking(""));
        assert_eq!(walk.newer(&all, ""), None);
    }

    #[test]
    fn a_single_message_can_be_recalled_and_put_away() {
        let all = entries(&["only"]);
        let mut walk = Recall::default();
        assert_eq!(walk.older(&all, "  \n"), Some("only".into()));
        assert_eq!(walk.older(&all, "only"), None);
        // The blank draft comes back as it was.
        assert_eq!(walk.newer(&all, "only"), Some("  \n".into()));
    }

    #[test]
    fn nothing_to_recall_or_a_draft_in_the_way_changes_nothing() {
        let mut walk = Recall::default();
        assert_eq!(walk.older(&[], ""), None);
        assert_eq!(walk.older(&entries(&["a"]), "typed"), None);
        assert_eq!(walk.newer(&entries(&["a"]), ""), None);
    }

    #[test]
    fn editing_a_recalled_message_turns_it_into_a_draft() {
        let all = entries(&["one", "two"]);
        let mut walk = Recall::default();
        assert_eq!(walk.older(&all, ""), Some("two".into()));
        assert!(walk.is_walking("two"));
        assert!(!walk.is_walking("two!"));
        assert_eq!(walk.older(&all, "two!"), None);
        assert_eq!(walk.newer(&all, "two!"), None);
        // A fresh walk needs an empty field again.
        assert_eq!(walk.older(&all, "two!"), None);
        assert_eq!(walk.older(&all, ""), Some("two".into()));
    }

    #[test]
    fn a_shorter_history_does_not_panic() {
        let mut walk = Recall::default();
        let long = entries(&["a", "b", "c"]);
        assert_eq!(walk.older(&long, ""), Some("c".into()));
        // Rows were removed meanwhile, for instance by a revert.
        let short = entries(&["a"]);
        assert_eq!(walk.older(&short, "c"), Some("a".into()));
        assert_eq!(walk.older(&short, "a"), None);
    }
}
