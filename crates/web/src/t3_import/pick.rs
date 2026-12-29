//! What of a plan is proposed, ticked and written on this device.

use crate::prefs::PrefsData;
use crate::sessions::{Thing, count_of};
use rustycrew_i18n::{one, t};
use rustycrew_proto::{ImportGroup, ImportLine, ImportPlan, ImportPref, ImportState, pref_words};
use serde_json::Value;
use std::collections::BTreeSet;

pub type Picked = BTreeSet<String>;

fn as_json(prefs: &PrefsData) -> Option<Value> {
    serde_json::to_value(prefs).ok()
}

/// The preferences with one of them changed. `None` when this version cannot hold it.
pub fn with_pref(prefs: &PrefsData, pref: &ImportPref) -> Option<PrefsData> {
    let mut all = as_json(prefs)?;
    *all.get_mut(&pref.key)? = pref.value.clone();
    serde_json::from_value(all).ok()
}

/// The server does not know the preferences of this browser: those lines are compared here.
pub fn compare(mut plan: ImportPlan, prefs: &PrefsData) -> ImportPlan {
    let ours = as_json(prefs).unwrap_or_default();
    for line in plan.groups.iter_mut().flat_map(|group| &mut group.lines) {
        let Some(pref) = &line.pref else { continue };
        // The server wrote these in English: they are said again in the language of this page.
        for change in &mut line.changes {
            change.to = pref_words(&pref.key, &pref.value);
        }
        let Some(now) = ours
            .get(&pref.key)
            .filter(|_| with_pref(prefs, pref).is_some())
        else {
            line.state = ImportState::Blocked;
            line.wanted = false;
            line.notes = vec![
                t!(
                    "This version of RustyCrew does not have it.",
                    "Cette version de RustyCrew ne l’a pas."
                )
                .into(),
            ];
            continue;
        };
        if *now == pref.value {
            line.state = ImportState::Same;
            line.wanted = false;
            line.notes.clear();
        } else {
            line.state = ImportState::Change;
            for change in &mut line.changes {
                change.from = Some(pref_words(&pref.key, now));
            }
        }
    }
    plan
}

/// What is ticked at first.
pub fn proposed(plan: &ImportPlan) -> Picked {
    let wanted = plan.lines().filter(|line| line.wanted);
    wanted.map(|line| line.id.clone()).collect()
}

/// What the box of a group stands for: the lines worth importing, or all that can be when
/// none is.
pub fn boxed(group: &ImportGroup) -> Vec<&ImportLine> {
    let open = || group.lines.iter().filter(|line| line.state.is_open());
    let wanted: Vec<_> = open().filter(|line| line.wanted).collect();
    if wanted.is_empty() {
        open().collect()
    } else {
        wanted
    }
}

/// Whether the box of a group is ticked, or partly.
pub fn ticked(group: &ImportGroup, picked: &Picked) -> (bool, bool) {
    let all = boxed(group);
    let on = all.iter().filter(|line| picked.contains(&line.id)).count();
    let any = group.lines.iter().any(|line| picked.contains(&line.id));
    let full = !all.is_empty() && on == all.len();
    (full, any && !full)
}

/// "3 of 5", or what there is instead.
pub fn count_words(group: &ImportGroup, picked: &Picked) -> String {
    let open = group
        .lines
        .iter()
        .filter(|line| line.state.is_open())
        .count();
    let on = group
        .lines
        .iter()
        .filter(|line| picked.contains(&line.id))
        .count();
    let same = |line: &ImportLine| line.state == ImportState::Same;
    match open {
        0 if group.lines.iter().all(same) => t!("Already the same", "Déjà identique").into(),
        0 => t!("Nothing to import", "Rien à importer").into(),
        _ if one(on) => t!(
            format!("{on} of {open} selected"),
            format!("{on} sur {open} sélectionné")
        ),
        _ => t!(
            format!("{on} of {open} selected"),
            format!("{on} sur {open} sélectionnés")
        ),
    }
}

/// The lines of a group in the parts they are shown in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    pub proposed: Vec<ImportLine>,
    /// Nobody chose them in T3 Code.
    pub defaults: Vec<ImportLine>,
    pub blocked: Vec<ImportLine>,
    pub same: Vec<ImportLine>,
}

pub fn parts(group: &ImportGroup) -> Parts {
    let mut parts = Parts::default();
    for line in &group.lines {
        let part = match line.state {
            ImportState::Same => &mut parts.same,
            ImportState::Blocked => &mut parts.blocked,
            _ if line.wanted => &mut parts.proposed,
            _ => &mut parts.defaults,
        };
        part.push(line.clone());
    }
    parts
}

pub fn state_words(state: ImportState) -> &'static str {
    match state {
        ImportState::New => t!("New", "Nouveau"),
        ImportState::Change => t!("Changes", "Change"),
        ImportState::Same => t!("Same", "Identique"),
        ImportState::Blocked => t!("Not possible", "Impossible"),
    }
}

pub fn button_words(picked: usize) -> String {
    match picked {
        0 => t!("Import", "Importer").into(),
        n => {
            let items = count_of(n, Thing::Item);
            t!(format!("Import {items}"), format!("Importer {items}"))
        }
    }
}

pub fn result_words(done: usize, failed: usize) -> String {
    match (done, failed) {
        (0, 0) => t!(
            "Nothing was left to import.",
            "Il ne restait rien à importer."
        )
        .into(),
        (done, 0) => {
            let items = count_of(done, Thing::Item);
            t!(
                format!("Imported {items}."),
                format!("Importation réussie : {items}.")
            )
        }
        (0, _) => t!("Nothing was imported.", "Rien n’a été importé.").into(),
        (done, failed) => {
            let items = count_of(done, Thing::Item);
            t!(
                format!("Imported {items}, {failed} not."),
                format!("Importation : {items}, {failed} en échec.")
            )
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rustycrew_proto::{IMPORT_PREFS, ImportArea, ImportChange};
    use serde_json::json;

    pub fn line(id: &str, state: ImportState, wanted: bool) -> ImportLine {
        ImportLine {
            id: id.into(),
            title: id.into(),
            state,
            changes: Vec::new(),
            notes: Vec::new(),
            wanted,
            pref: None,
        }
    }

    fn pref(key: &str, value: Value) -> ImportLine {
        ImportLine {
            changes: vec![ImportChange {
                label: String::new(),
                from: None,
                to: pref_words(key, &value),
            }],
            notes: vec!["Nobody changed it in T3 Code.".into()],
            pref: Some(ImportPref {
                key: key.into(),
                value,
            }),
            ..line(key, ImportState::Change, true)
        }
    }

    fn group(lines: Vec<ImportLine>) -> ImportGroup {
        ImportGroup {
            area: ImportArea::Settings,
            lines,
        }
    }

    #[test]
    fn every_preference_the_server_names_can_be_kept_here() {
        let prefs = PrefsData::default();
        for (key, values) in IMPORT_PREFS {
            for value in *values {
                let pref = ImportPref {
                    key: (*key).into(),
                    value: serde_json::from_str(value).unwrap(),
                };
                let next = with_pref(&prefs, &pref).unwrap_or_else(|| panic!("{key} {value}"));
                let kept = as_json(&next).unwrap();
                assert_eq!(kept[key], pref.value, "{key}");
            }
        }
    }

    #[test]
    fn preferences_are_compared_with_those_of_this_browser() {
        let prefs = PrefsData {
            contrast: 120,
            ..PrefsData::default()
        };
        let plan = ImportPlan {
            groups: vec![group(vec![
                pref("contrast", json!(120)),
                pref("chat_width", json!("wide")),
                pref("chat_width", json!("huge")),
                pref("not_a_preference", json!(1)),
                line("server", ImportState::New, true),
            ])],
            ..ImportPlan::default()
        };
        let plan = compare(plan, &prefs);
        let states: Vec<_> = plan.lines().map(|line| (line.state, line.wanted)).collect();
        assert_eq!(
            states,
            [
                (ImportState::Same, false),
                (ImportState::Change, true),
                (ImportState::Blocked, false),
                (ImportState::Blocked, false),
                (ImportState::New, true),
            ]
        );
        let width = &plan.groups[0].lines[1].changes[0];
        assert_eq!(
            (width.from.as_deref(), width.to.as_str()),
            (Some("Comfortable"), "Wide")
        );
        assert_eq!(compare(plan.clone(), &prefs), plan);
        assert_eq!(
            proposed(&plan),
            ["chat_width", "server"].map(String::from).into()
        );
    }

    #[test]
    fn the_box_of_a_group_leaves_out_what_nobody_chose() {
        let group = group(vec![
            line("a", ImportState::New, true),
            line("b", ImportState::Change, false),
            line("c", ImportState::Blocked, false),
        ]);
        let picked = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Picked>();
        assert_eq!(boxed(&group).len(), 1);
        assert_eq!(ticked(&group, &picked(&[])), (false, false));
        assert_eq!(ticked(&group, &picked(&["a"])), (true, false));
        assert_eq!(ticked(&group, &picked(&["b"])), (false, true));
        assert_eq!(count_words(&group, &picked(&["a"])), "1 of 2 selected");
        let parts = parts(&group);
        assert_eq!((parts.proposed.len(), parts.defaults.len()), (1, 1));
        assert_eq!((parts.blocked.len(), parts.same.len()), (1, 0));
    }

    #[test]
    fn a_group_with_nothing_to_import_says_so() {
        let same = group(vec![line("a", ImportState::Same, false)]);
        assert_eq!(count_words(&same, &Picked::new()), "Already the same");
        assert_eq!(ticked(&same, &Picked::new()), (false, false));
        let blocked = group(vec![line("a", ImportState::Blocked, false)]);
        assert_eq!(count_words(&blocked, &Picked::new()), "Nothing to import");
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(button_words(0), "Import");
        assert_eq!(button_words(1), "Import 1 item");
        assert_eq!(result_words(2, 0), "Imported 2 items.");
        assert_eq!(result_words(2, 1), "Imported 2 items, 1 not.");
        assert_eq!(result_words(0, 1), "Nothing was imported.");
        assert_eq!(result_words(0, 0), "Nothing was left to import.");
    }
}
