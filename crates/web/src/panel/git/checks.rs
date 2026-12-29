//! The checks of a pull request, those that need a look first.

use crate::clock::{Elapsed, duration};
use crate::panel::count;
use crate::ui::{Button, Glyph, Icon, Kind, Size, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{CheckStatus, PrCheck};

/// How many show before "Show all".
const FEW: usize = 6;

/// Failures, then what runs, then the rest.
fn rank(status: CheckStatus) -> u8 {
    match status {
        CheckStatus::Failed | CheckStatus::Cancelled => 0,
        CheckStatus::Running | CheckStatus::Queued => 1,
        CheckStatus::Passed | CheckStatus::Skipped | CheckStatus::Unknown => 2,
    }
}

pub fn is_running(checks: &[PrCheck]) -> bool {
    checks.iter().any(|check| rank(check.status) == 1)
}

fn sorted(mut checks: Vec<PrCheck>) -> Vec<PrCheck> {
    checks.sort_by_key(|check| rank(check.status));
    checks
}

/// Icon, class and words for all of them together.
fn overall(checks: &[PrCheck]) -> (Icon, &'static str, &'static str) {
    match checks.iter().map(|check| rank(check.status)).min() {
        Some(0) => (
            Icon::CircleX,
            "check-failed",
            t!(
                "Some checks were not successful",
                "Certaines vérifications n’ont pas réussi"
            ),
        ),
        Some(1) => (
            Icon::CircleDot,
            "check-running",
            t!(
                "Some checks haven't completed yet",
                "Des vérifications sont encore en cours"
            ),
        ),
        _ => (
            Icon::CircleCheck,
            "check-passed",
            t!(
                "All checks have passed",
                "Toutes les vérifications ont réussi"
            ),
        ),
    }
}

/// `1 failed, 2 running, 3 passed`, without those that are none.
fn summary(checks: &[PrCheck]) -> String {
    // The status, its word for one check and for several.
    let names = [
        (
            CheckStatus::Failed,
            t!("failed", "échouée"),
            t!("failed", "échouées"),
        ),
        (
            CheckStatus::Cancelled,
            t!("cancelled", "annulée"),
            t!("cancelled", "annulées"),
        ),
        (
            CheckStatus::Running,
            t!("running", "en cours"),
            t!("running", "en cours"),
        ),
        (
            CheckStatus::Queued,
            t!("queued", "en attente"),
            t!("queued", "en attente"),
        ),
        (
            CheckStatus::Passed,
            t!("passed", "réussie"),
            t!("passed", "réussies"),
        ),
        (
            CheckStatus::Skipped,
            t!("skipped", "ignorée"),
            t!("skipped", "ignorées"),
        ),
    ];
    let parts = names.into_iter().filter_map(|(status, single, plural)| {
        let number = checks.iter().filter(|check| check.status == status).count();
        (number > 0).then(|| count(number, single, plural))
    });
    parts.collect::<Vec<_>>().join(", ")
}

#[component]
pub fn Checks(checks: Vec<PrCheck>) -> impl IntoView {
    if checks.is_empty() {
        return view! { <p class="note">{t!("No checks reported", "Aucune vérification signalée")}</p> }.into_any();
    }
    let (icon, class, words) = overall(&checks);
    let total = checks.len();
    let summary = summary(&checks);
    let checks = StoredValue::new(sorted(checks));
    let all = RwSignal::new(total <= FEW);
    view! {
        <div class="checks">
            <header>
                <span class=class><Glyph icon/></span>
                <span><strong>{words}</strong><small>{summary}</small></span>
            </header>
            <ul>
                {move || {
                    let shown = if all.get() { total } else { FEW };
                    checks.with_value(|checks| checks.iter().take(shown).cloned().map(line).collect_view())
                }}
            </ul>
            <Show when=move || { total > FEW }>
                <Button
                    kind=Kind::GhostMuted size=Size::Xs
                    attr:aria-expanded=move || if all.get() { "true" } else { "false" }
                    on:click=move |_| all.update(|all| *all = !*all)
                >{move || if all.get() {
                        t!("Show less", "Voir moins").to_owned()
                    } else {
                        let checks = count(total, t!("check", "vérification"), t!("checks", "vérifications"));
                        t!(format!("Show all {checks}"), format!("Voir les {checks}"))
                    }}</Button>
            </Show>
        </div>
    }
    .into_any()
}

fn line(check: PrCheck) -> impl IntoView {
    let (icon, class, words) = match check.status {
        CheckStatus::Queued => (
            Icon::CircleDashed,
            "check-quiet",
            t!("Queued", "En attente"),
        ),
        CheckStatus::Running => (
            Icon::LoaderCircle,
            "check-running",
            t!("Running", "En cours"),
        ),
        CheckStatus::Passed => (Icon::CircleCheck, "check-passed", t!("Passed", "Réussie")),
        CheckStatus::Failed => (Icon::CircleX, "check-failed", t!("Failed", "Échouée")),
        CheckStatus::Skipped => (Icon::CircleSlash, "check-quiet", t!("Skipped", "Ignorée")),
        CheckStatus::Cancelled => (Icon::OctagonX, "check-quiet", t!("Cancelled", "Annulée")),
        CheckStatus::Unknown => (
            Icon::CircleHelp,
            "check-quiet",
            t!("Unknown state", "État inconnu"),
        ),
    };
    let mark = if check.status == CheckStatus::Running {
        view! { <Spinner label=words/> }.into_any()
    } else {
        view! { <span role="img" aria-label=words><Glyph icon/></span> }.into_any()
    };
    let took = match (check.duration_ms(), check.started_at) {
        // One that never ran.
        (Some(0), _) => None,
        (Some(took), _) => i64::try_from(took)
            .ok()
            .map(|took| duration(took).into_any()),
        (None, Some(start)) if check.status == CheckStatus::Running => {
            Some(view! { <Elapsed start/> }.into_any())
        }
        _ => None,
    };
    let name = check.name.clone();
    view! {
        <li>
            <span class=class data-tip=words>{mark}</span>
            <span class="truncate" dir="auto">{check.name}</span>
            {took.map(|took| view! { <small class="tabular">{took}</small> })}
            {check.url.map(|url| view! {
                <a
                    href=url target="_blank" rel="noopener noreferrer"
                    aria-label=t!(format!("Details of {name}"), format!("Détails de {name}"))
                >{t!("Details", "Détails")}</a>
            })}
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, status: CheckStatus) -> PrCheck {
        PrCheck {
            name: name.into(),
            status,
            started_at: None,
            completed_at: None,
            url: None,
        }
    }

    #[test]
    fn those_that_need_a_look_come_first() {
        let checks = sorted(vec![
            check("a", CheckStatus::Passed),
            check("b", CheckStatus::Running),
            check("c", CheckStatus::Failed),
            check("d", CheckStatus::Queued),
            check("e", CheckStatus::Skipped),
        ]);
        let names: Vec<&str> = checks.iter().map(|check| check.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "d", "a", "e"]);
        assert_eq!(
            summary(&checks),
            "1 failed, 1 running, 1 queued, 1 passed, 1 skipped"
        );
        assert!(is_running(&checks));
        assert!(!is_running(&[]));
    }

    #[test]
    fn the_worst_check_speaks_for_all() {
        let said = |status: &[CheckStatus]| {
            let checks: Vec<PrCheck> = status.iter().map(|s| check("x", *s)).collect();
            overall(&checks).1
        };
        use CheckStatus::{Cancelled, Failed, Passed, Queued, Skipped};
        assert_eq!(said(&[Passed, Failed, Queued]), "check-failed");
        assert_eq!(said(&[Cancelled]), "check-failed");
        assert_eq!(said(&[Passed, Queued]), "check-running");
        assert_eq!(said(&[Passed, Skipped]), "check-passed");
    }
}
