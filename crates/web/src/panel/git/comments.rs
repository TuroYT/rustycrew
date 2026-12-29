//! The conversation of a pull request, with the order and the filter the browser keeps.

use crate::clock::Ago;
use crate::prefs::storage;
use crate::thread::markdown::Markdown;
use crate::ui::{Button, Glyph, Icon, Kind, MenuButton, MenuEntry, Size, button_classes};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{PrComment, ReviewDecision};
use serde::{Deserialize, Serialize};

const ORDER: &str = "rustycrew:pr-comments-newest-first";
const FILTER: &str = "rustycrew:pr-comments-shown";

/// What is shown besides what people have yet to settle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Filter {
    bots: bool,
    settled: bool,
}

impl Filter {
    fn shows(self, comment: &PrComment) -> bool {
        // The verdict of a bot decides on the pull request like that of anybody else.
        let counts = comment.verdict != ReviewDecision::None
            || !comment.bot
            || comment.replies.iter().any(|reply| !reply.bot);
        (self.settled || !comment.settled) && (self.bots || counts)
    }
}

fn arranged(comments: &[PrComment], filter: Filter, newest_first: bool) -> Vec<PrComment> {
    let shown = comments.iter().filter(|comment| filter.shows(comment));
    let mut shown: Vec<PrComment> = shown.cloned().collect();
    shown.sort_by_key(|comment| comment.created_at);
    if newest_first {
        shown.reverse();
    }
    shown
}

fn all_hidden(total: usize) -> String {
    match total {
        1 => t!(
            "The only comment is hidden by the filter.",
            "Le seul commentaire est masqué par le filtre."
        )
        .into(),
        total => t!(
            format!("All {total} comments are hidden by the filter."),
            format!("Les {total} commentaires sont tous masqués par le filtre.")
        ),
    }
}

#[component]
pub fn Comments(
    comments: Vec<PrComment>,
    /// Why the reviews are not among them.
    reviews_error: Option<String>,
    asking: RwSignal<bool>,
    on_retry: Callback<web_sys::MouseEvent>,
) -> impl IntoView {
    let is_whole = reviews_error.is_none();
    let total = comments.len();
    let newest_first = RwSignal::new(storage::get_json(ORDER).unwrap_or(true));
    let filter = RwSignal::new(storage::get_json::<Filter>(FILTER).unwrap_or_default());
    let turn = move |_| {
        let newest = !newest_first.get_untracked();
        newest_first.set(newest);
        storage::set(ORDER, &newest);
    };
    let shown = Memo::new(move |_| arranged(&comments, filter.get(), newest_first.get()));
    let hidden = Memo::new(move |_| total - shown.with(Vec::len));
    view! {
        <section>
            <header class="request-comments">
                <h3>{t!(format!("Comments ({total})"), format!("Commentaires ({total})"))}</h3>
                <Show when=move || { total > 0 }>
                    <FilterMenu filter hidden/>
                </Show>
                <Show when=move || { total > 1 }>
                    <Button kind=Kind::GhostMuted size=Size::Xs icon=Icon::ArrowUpDown on:click=turn>
                        {move || if newest_first.get() {
                                t!("Newest first", "Plus récents d’abord")
                            } else {
                                t!("Oldest first", "Plus anciens d’abord")
                            }}
                    </Button>
                </Show>
            </header>
            {reviews_error.map(|error| view! {
                <div class="request-unread" role="alert">
                    <p class="note note-error">
                        {t!("Reviews could not be loaded, so some may be missing here. ", "Les relectures n’ont pas pu être chargées, il peut en manquer ici. ")}{error}
                    </p>
                    <Button
                        kind=Kind::Outline size=Size::Xs busy=asking
                        on:click=move |event| on_retry.run(event)
                    >{t!("Try again", "Réessayer")}</Button>
                </div>
            })}
            {(total == 0 && is_whole).then(|| view! { <p class="note">{t!("No comments yet.", "Aucun commentaire pour le moment.")}</p> })}
            <Show when=move || { total > 0 && hidden.get() == total }>
                <p class="note">{all_hidden(total)}</p>
            </Show>
            {move || shown.get().into_iter().map(|comment| view! { <Comment comment/> }).collect_view()}
        </section>
    }
}

#[component]
fn FilterMenu(filter: RwSignal<Filter>, hidden: Memo<usize>) -> impl IntoView {
    let toggle = move |change: fn(&mut Filter)| {
        filter.update(change);
        storage::set(FILTER, &filter.get_untracked());
    };
    let entries = move || {
        vec![
            MenuEntry::heading(t!("Show", "Afficher")),
            MenuEntry::item(t!("Bot comments", "Commentaires de bots"), move || {
                toggle(|filter| filter.bots = !filter.bots);
            })
            .checked(Signal::derive(move || filter.get().bots))
            .stay()
            .into(),
            MenuEntry::item(
                t!("Resolved or dismissed", "Résolus ou écartés"),
                move || {
                    toggle(|filter| filter.settled = !filter.settled);
                },
            )
            .checked(Signal::derive(move || filter.get().settled))
            .stay()
            .into(),
        ]
    };
    view! {
        <MenuButton
            label={t!("Filter comments", "Filtrer les commentaires")}
            class=button_classes(Kind::GhostMuted, Size::Xs)
            entries
        >
            <Glyph icon=Icon::ListFilter/>
            {move || match hidden.get() {
                0 => t!("Filter", "Filtrer").to_owned(),
                1 => t!("1 hidden".to_owned(), "1 masqué".to_owned()),
                hidden => t!(format!("{hidden} hidden"), format!("{hidden} masqués")),
            }}
        </MenuButton>
    }
}

fn verdict_badge(verdict: ReviewDecision) -> Option<(&'static str, &'static str)> {
    match verdict {
        ReviewDecision::Approved => Some(("review-approved", t!("Approved", "Approuvée"))),
        ReviewDecision::ChangesRequested => Some((
            "review-changes",
            t!("Changes requested", "Modifications demandées"),
        )),
        ReviewDecision::ReviewRequired | ReviewDecision::None => None,
    }
}

#[component]
fn Comment(comment: PrComment) -> impl IntoView {
    let settled = match comment.place {
        Some(_) => t!("Resolved", "Résolu"),
        None => t!("Dismissed", "Écarté"),
    };
    let is_settled = comment.settled;
    let place = comment.place.clone().map(|place| match place.line {
        Some(line) => format!("{}:{line}", place.path),
        None => place.path,
    });
    let verdict = verdict_badge(comment.verdict);
    let replies = comment.replies.clone();
    view! {
        <article class="request-comment">
            {place.map(|place| view! {
                <p class="request-place"><bdi class="truncate" title=place.clone()>{place.clone()}</bdi></p>
            })}
            <Message comment>
                {verdict.map(|(class, words)| view! { <span class=class>{words}</span> })}
                {is_settled.then(|| view! {
                    <span class="badge badge-outline">{settled}</span>
                })}
            </Message>
            {replies.into_iter().map(|comment| view! {
                <div class="request-reply"><Message comment>""</Message></div>
            }).collect_view()}
        </article>
    }
}

#[component]
fn Message(comment: PrComment, children: Children) -> impl IntoView {
    view! {
        <header>
            <strong dir="auto">{comment.author}</strong>
            {comment.bot.then(|| view! { <span class="badge badge-outline">"Bot"</span> /* not translated */ })}
            {children()}
            <Ago at=comment.created_at/>
            {comment.url.map(|url| view! {
                <a
                    href=url target="_blank" rel="noopener noreferrer"
                    aria-label={t!("Open the comment in the browser", "Ouvrir le commentaire dans le navigateur")}
                    data-tip={t!("Open the comment in the browser", "Ouvrir le commentaire dans le navigateur")}
                ><Glyph icon=Icon::ExternalLink/></a>
            })}
        </header>
        {(!comment.body.trim().is_empty()).then(|| view! {
            <Markdown text=comment.body streaming=false/>
        })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(at: i64) -> PrComment {
        PrComment {
            author: String::new(),
            bot: false,
            body: String::new(),
            created_at: at,
            url: None,
            settled: false,
            verdict: ReviewDecision::None,
            place: None,
            replies: Vec::new(),
        }
    }

    #[test]
    fn comments_go_both_ways() {
        let all = [comment(2), comment(3), comment(1)];
        let at = |newest| {
            let comments = arranged(&all, Filter::default(), newest);
            comments.iter().map(|c| c.created_at).collect::<Vec<_>>()
        };
        assert_eq!(at(true), [3, 2, 1]);
        assert_eq!(at(false), [1, 2, 3]);
        assert!(arranged(&[], Filter::default(), true).is_empty());
    }

    #[test]
    fn bots_and_settled_threads_wait_to_be_asked_for() {
        let bot = PrComment {
            bot: true,
            ..comment(1)
        };
        let settled = PrComment {
            settled: true,
            ..comment(1)
        };
        let bots = Filter {
            bots: true,
            settled: false,
        };
        let old = Filter {
            bots: false,
            settled: true,
        };
        let none = Filter::default();
        assert!(none.shows(&comment(1)));
        assert!(!none.shows(&bot) && bots.shows(&bot) && !old.shows(&bot));
        assert!(!none.shows(&settled) && !bots.shows(&settled) && old.shows(&settled));

        let answered = PrComment {
            replies: vec![comment(2)],
            ..bot.clone()
        };
        assert!(none.shows(&answered), "a person took part");
        let approved = PrComment {
            verdict: ReviewDecision::Approved,
            ..bot
        };
        assert!(none.shows(&approved), "its verdict counts");
    }

    #[test]
    fn an_empty_list_says_what_hides_it() {
        assert_eq!(all_hidden(1), "The only comment is hidden by the filter.");
        assert_eq!(all_hidden(2), "All 2 comments are hidden by the filter.");
    }
}
