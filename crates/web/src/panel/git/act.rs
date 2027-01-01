//! What a person does to a pull request from its panel: merge it, take its branch, answer it,
//! and have the agent follow it. Nothing is sent without a click.

use super::checks::is_running;
use crate::app::{App, use_app};
use crate::net::Connection;
use crate::panel::drafts::{self, Field};
use crate::thread_actions::watch_pull_request;
use crate::ui::{
    Button, Choice, Glyph, Icon, Kind, MenuButton, MenuEntry, Question, Size, Switch, Toast,
    button_classes,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{plural, t, tf};
use rustycrew_proto::rpc::{PrCheckout, PrCommentAdd, PrMerge, PrReviewAdd, Rpc};
use rustycrew_proto::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Doing {
    Merge,
    Checkout,
    Comment,
    Approve,
    RequestChanges,
}

/// One action at a time on one pull request. Lives as long as its tab, not as the detail,
/// which is drawn again after each answer of GitHub.
#[derive(Clone, Copy)]
pub struct Act {
    app: App,
    thread: StoredValue<ThreadId>,
    number: u64,
    doing: RwSignal<Option<Doing>>,
    /// Reads the pull request again.
    again: RwSignal<u32>,
}

impl Act {
    pub fn new(thread: ThreadId, number: u64, again: RwSignal<u32>) -> Self {
        Self {
            app: use_app(),
            thread: StoredValue::new(thread),
            number,
            doing: RwSignal::new(None),
            again,
        }
    }

    fn is(self, doing: Doing) -> Signal<bool> {
        Signal::derive(move || self.doing.get() == Some(doing))
    }

    /// Another action runs, or nothing can reach the server.
    fn is_held(self) -> bool {
        self.doing.get().is_some() || self.app.net.status.get() != Connection::Live
    }

    /// Sends one action, unless another one runs. `done` is told whether it worked, by then
    /// perhaps with the tab closed.
    fn send<R: Rpc>(
        self,
        doing: Doing,
        call: impl FnOnce(ThreadId) -> R,
        said: String,
        failed: &'static str,
        done: impl FnOnce(ThreadId) + 'static,
    ) where
        R::Output: 'static,
    {
        let Some(thread) = self.thread.try_get_value() else {
            return;
        };
        if self.doing.try_get_untracked().flatten().is_some() {
            return;
        }
        self.doing.set(Some(doing));
        let reply = self.app.net.call(call(thread.clone()));
        spawn_local(async move {
            let reply = reply.await;
            self.doing.try_set(None);
            let toasts = self.app.ui.toasts;
            match reply {
                Ok(_) => {
                    toasts.success(said);
                    done(thread);
                }
                Err(error) => {
                    toasts.show(Toast::error(failed).text(error.message).stay());
                }
            }
            // Also after a refusal: what is on screen may be why.
            self.again.try_update(|times| *times += 1);
        });
    }

    fn merge(self, method: MergeMethod, head: String) {
        let number = self.number;
        self.send(
            Doing::Merge,
            move |thread_id| PrMerge {
                thread_id,
                number,
                method,
                head,
            },
            tf!(
                "Pull request #{number} merged",
                "Pull request #{number} fusionnée"
            ),
            t!(
                "The pull request was not merged",
                "La pull request n’a pas été fusionnée"
            ),
            |_| {},
        );
    }

    fn checkout(self) {
        let number = self.number;
        self.send(
            Doing::Checkout,
            move |thread_id| PrCheckout { thread_id, number },
            tf!(
                "The folder is now on the branch of #{number}",
                "Le dossier est maintenant sur la branche de #{number}"
            ),
            t!(
                "The branch was not checked out",
                "La branche n’a pas été récupérée"
            ),
            |_| {},
        );
    }
}

fn is_open(state: PrState) -> bool {
    matches!(state, PrState::Open | PrState::Draft)
}

/// What the button says, and what it does to the commits.
fn method_words(method: MergeMethod) -> Option<(&'static str, &'static str)> {
    Some(match method {
        MergeMethod::Merge => (
            t!("Merge", "Fusionner"),
            t!(
                "Keeps its commits and adds a merge commit",
                "Garde ses commits et ajoute un commit de fusion"
            ),
        ),
        MergeMethod::Squash => (
            t!("Squash and merge", "Regrouper et fusionner"),
            t!(
                "Puts all its commits into one",
                "Réunit tous ses commits en un seul"
            ),
        ),
        MergeMethod::Rebase => (
            t!("Rebase and merge", "Rebaser et fusionner"),
            t!(
                "Puts its commits one by one after the last one",
                "Place ses commits un par un après le dernier"
            ),
        ),
        MergeMethod::Unknown => return None,
    })
}

/// Why it cannot be merged right now.
fn obstacle(detail: &PrDetail) -> Option<&'static str> {
    if detail.pr.state == PrState::Draft {
        Some(t!(
            "A draft cannot be merged. Mark it as ready on GitHub first.",
            "Un brouillon ne peut pas être fusionné. Marquez-le d’abord comme prêt sur GitHub."
        ))
    } else if detail.mergeable == Mergeable::Conflicting {
        Some(t!(
            "Resolve the conflicts before you merge.",
            "Résolvez les conflits avant de fusionner."
        ))
    } else if detail.head_sha.is_empty() {
        Some(t!(
            "GitHub did not say what its newest commit is. Refresh, then merge.",
            "GitHub n’a pas indiqué son dernier commit. Actualisez, puis fusionnez."
        ))
    } else {
        None
    }
}

/// What the person should know before merging: GitHub may allow it all the same.
fn warnings(detail: &PrDetail) -> Vec<String> {
    let has_status = |status| detail.checks.iter().filter(|c| c.status == status).count();
    let failed = has_status(CheckStatus::Failed) + has_status(CheckStatus::Cancelled);
    let mut all = Vec::new();
    if failed > 0 {
        all.push(plural!(
            failed,
            [
                "{failed} check did not pass.",
                "{failed} checks did not pass."
            ],
            [
                "{failed} vérification n’a pas réussi.",
                "{failed} vérifications n’ont pas réussi."
            ]
        ));
    }
    if is_running(&detail.checks) {
        all.push(
            t!(
                "Checks are still running.",
                "Des vérifications sont encore en cours."
            )
            .into(),
        );
    }
    let review = match detail.review {
        ReviewDecision::ChangesRequested => Some(t!(
            "A reviewer asked for changes.",
            "Un relecteur a demandé des modifications."
        )),
        ReviewDecision::ReviewRequired => Some(t!(
            "A review is still missing.",
            "Une relecture manque encore."
        )),
        ReviewDecision::Approved | ReviewDecision::None => None,
    };
    all.extend(review.map(str::to_owned));
    all
}

/// Before running code from a fork.
pub fn fork_warning() -> &'static str {
    t!(
        "Its branch comes from a fork. Read the changes before you or an agent run anything from it.",
        "Sa branche vient d’un fork. Lisez les changements avant que vous ou un agent n’en exécutiez quoi que ce soit."
    )
}

/// Merge, and take the branch. Beside the link to GitHub.
#[component]
pub fn Actions(act: Act, detail: PrDetail) -> impl IntoView {
    let app = act.app;
    let is_open = is_open(detail.pr.state);
    let methods: Vec<MergeMethod> = detail
        .merge_methods
        .iter()
        .copied()
        .filter(|method| method_words(*method).is_some())
        .collect();
    let can_merge = is_open && !methods.is_empty();
    let is_blocked = obstacle(&detail).is_some();
    let detail = StoredValue::new(detail);
    let held = Signal::derive(move || act.is_held());
    let ask_merge = move |method: MergeMethod| {
        let Some((label, effect)) = method_words(method) else {
            return;
        };
        let Some(detail) = detail.try_get_value() else {
            return;
        };
        let mut body = warnings(&detail);
        body.push(format!("{effect}."));
        body.push(
            t!(
                "This changes the repository on GitHub. Its branch is not deleted.",
                "Cela modifie le dépôt sur GitHub. Sa branche n’est pas supprimée."
            )
            .into(),
        );
        let (number, base, head) = (detail.pr.number, detail.pr.base, detail.head_sha);
        app.ui.ask(
            Question::new(
                tf!(
                    "Merge #{number} into {base}?",
                    "Fusionner #{number} dans {base} ?"
                ),
                body.join(" "),
            ),
            vec![Choice::primary(label, move || {
                act.merge(method, head.clone())
            })],
        );
    };
    let ask_checkout = move |_| {
        let (Some(detail), Some(id)) = (detail.try_get_value(), act.thread.try_get_value()) else {
            return;
        };
        let Some(thread) = app.shell.thread_untracked(&id) else {
            return;
        };
        let mut body = tf!(
            "This folder switches to the branch {}. It must have no uncommitted changes.",
            "Ce dossier passe sur la branche {}. Il ne doit pas avoir de changements non commités.",
            detail.pr.head
        );
        if detail.from_fork {
            body.push(' ');
            body.push_str(fork_warning());
        }
        let number = detail.pr.number;
        app.ui.ask(
            Question::new(
                tf!(
                    "Check out #{number}?",
                    "Récupérer la branche de #{number} ?"
                ),
                body,
            )
            .about([thread.workspace.path]),
            vec![Choice::primary(
                t!("Check out", "Récupérer la branche"),
                move || act.checkout(),
            )],
        );
    };
    let merge = move || match methods.as_slice() {
        [] => ().into_any(),
        [method] => {
            let method = *method;
            view! {
                <Button
                    size=Size::Xs icon=Icon::GitMerge busy=act.is(Doing::Merge)
                    disabled=Signal::derive(move || is_blocked || held.get())
                    on:click=move |_| ask_merge(method)
                >{method_words(method).map(|(label, _)| label)}</Button>
            }
            .into_any()
        }
        methods => {
            let methods = methods.to_vec();
            view! {
                <MenuButton
                    label={t!("Merge", "Fusionner")} class=button_classes(Kind::Outline, Size::Xs)
                    disabled=Signal::derive(move || is_blocked || held.get())
                    entries=move || {
                        let entry = |method: &MergeMethod| {
                            let method = *method;
                            let (label, effect) = method_words(method)?;
                            Some(MenuEntry::item(label, move || ask_merge(method)).hint(effect).into())
                        };
                        methods.iter().filter_map(entry).collect()
                    }
                >
                    <Glyph icon=Icon::GitMerge/>
                    {move || match act.is(Doing::Merge).get() {
                        true => t!("Merging", "Fusion en cours"),
                        false => t!("Merge", "Fusionner"),
                    }}
                    <Glyph icon=Icon::ChevronDown/>
                </MenuButton>
            }
            .into_any()
        }
    };
    let is_elsewhere = Memo::new(move |_| !act.is_of_thread());
    view! {
        <Show when=move || app.shell.full_access()>
            {can_merge.then(merge.clone())}
            <Show when=move || is_open && is_elsewhere.get()>
                <Button
                    size=Size::Xs icon=Icon::GitBranch busy=act.is(Doing::Checkout) disabled=held
                    on:click=ask_checkout
                >{t!("Check out", "Récupérer la branche")}</Button>
            </Show>
        </Show>
    }
}

/// Why the button to merge is off, when nothing else on the screen says it.
#[component]
pub fn Obstacle(act: Act, detail: PrDetail) -> impl IntoView {
    let can_merge = is_open(detail.pr.state) && !detail.merge_methods.is_empty();
    let why = obstacle(&detail).filter(|_| can_merge);
    let shown = move || why.filter(|_| act.app.shell.full_access());
    move || shown().map(|why| view! { <p class="note">{why}</p> })
}

impl Act {
    /// The pull request is the one of the thread. Tracked.
    fn is_of_thread(self) -> bool {
        let thread = self
            .thread
            .try_get_value()
            .and_then(|id| self.app.shell.thread(&id));
        thread
            .and_then(|thread| thread.pull_request)
            .is_some_and(|pr| pr.number == self.number)
    }
}

/// What wakes the agent, or that nothing does any more.
fn watch_hint(settings: &Settings, outside: bool) -> &'static str {
    match (settings.wake_on_checks, settings.wake_on_reviews) {
        (_, true) if outside => t!(
            "Its author is not a member of the repository. Only the reviews and comments of members wake the agent.",
            "Son auteur n’est pas membre du dépôt. Seuls les relectures et commentaires des membres réveillent l’agent."
        ),
        (true, false) if outside => t!(
            "Its author is not a member of the repository, so its failed checks do not wake the agent.",
            "Son auteur n’est pas membre du dépôt : ses vérifications échouées ne réveillent pas l’agent."
        ),
        (true, true) => t!(
            "RustyCrew sends it a message when a check fails, or when a review or a comment arrives.",
            "RustyCrew lui envoie un message quand une vérification échoue, ou quand une relecture ou un commentaire arrive."
        ),
        (true, false) => t!(
            "RustyCrew sends it a message when a check fails.",
            "RustyCrew lui envoie un message quand une vérification échoue."
        ),
        (false, true) => t!(
            "RustyCrew sends it a message when a review or a comment arrives.",
            "RustyCrew lui envoie un message quand une relecture ou un commentaire arrive."
        ),
        (false, false) => t!(
            "Failed checks and reviews are both off in Settings > Source control.",
            "Les vérifications échouées et les relectures sont toutes deux désactivées dans Réglages > Contrôle de source."
        ),
    }
}

/// What to store for a choice. One that the settings make too follows them.
fn choice(wanted: bool, by_default: bool) -> Option<bool> {
    (wanted != by_default).then_some(wanted)
}

/// Whether the agent of the thread is woken for its own open pull request.
#[component]
pub fn Watch(act: Act, state: PrState, outside: bool) -> impl IntoView {
    let app = act.app;
    let thread = move || app.shell.thread(&act.thread.try_get_value()?);
    let on = Signal::derive(move || {
        let settings = app.shell.settings;
        thread().is_some_and(|thread| settings.with(|s| thread.watches_pull_request(s)))
    });
    let change = move |wanted: bool| {
        let Some(thread) = untrack(thread) else {
            return;
        };
        let settings = app.shell.settings;
        let by_default = settings.with_untracked(|s| thread.watches_by_default(s));
        watch_pull_request(app, &thread.id, choice(wanted, by_default));
    };
    let nothing_wakes = move || {
        let settings = app.shell.settings;
        settings.with(|s| !s.wake_on_checks && !s.wake_on_reviews)
    };
    let is_shown =
        Memo::new(move |_| is_open(state) && app.shell.full_access() && act.is_of_thread());
    view! {
        <Show when=move || is_shown.get()>
            <Switch
                label={t!("Wake the agent", "Réveiller l’agent")} checked=on on_change=change
                hint=Signal::derive(move || app.shell.settings.with(|s| watch_hint(s, outside)).to_owned())
                disabled=Signal::derive(move || {
                    nothing_wakes() || app.net.status.get() != Connection::Live
                })
            />
        </Show>
    }
}

/// Why this text cannot be sent.
fn too_long(text: &str) -> Option<String> {
    // GitHub counts characters, not bytes.
    (text.trim().chars().count() > MAX_PR_TEXT).then(|| {
        tf!(
            "GitHub takes {MAX_PR_TEXT} characters at most. Shorten the text.",
            "GitHub accepte {MAX_PR_TEXT} caractères au plus. Raccourcissez le texte."
        )
    })
}

/// What reviewing needs: the commit that was read. `None` for one's own pull request, which
/// GitHub does not let one review, and for one that is over.
fn reviewed_head(detail: &PrDetail) -> Option<String> {
    let can_review = is_open(detail.pr.state) && !detail.own && !detail.head_sha.is_empty();
    can_review.then(|| detail.head_sha.clone())
}

/// A comment or a review. Stays as it is while the detail above is drawn again.
#[component]
pub fn Answer(act: Act, #[prop(into)] detail: Signal<Option<PrDetail>>) -> impl IntoView {
    let app = act.app;
    let number = act.number;
    let field = move || Field::PrAnswer(number);
    let text = RwSignal::new(act.thread.with_value(|id| drafts::text(id, &field())));
    let write = move |new: String| {
        act.thread
            .with_value(|id| drafts::set_text(id, field(), new.clone()));
        text.set(new);
    };
    let head = Memo::new(move |_| detail.with(|detail| detail.as_ref().and_then(reviewed_head)));
    // What was typed while it was sent is not thrown away.
    let forget = move |sent: String| {
        move |thread: ThreadId| {
            if drafts::text(&thread, &field()) == sent {
                drafts::forget(&thread, &field());
                text.try_set(String::new());
            }
        }
    };
    let comment = move |_| {
        let body = text.get_untracked();
        act.send(
            Doing::Comment,
            {
                let body = body.clone();
                move |thread_id| PrCommentAdd {
                    thread_id,
                    number,
                    body,
                }
            },
            t!("Comment posted", "Commentaire publié").into(),
            t!(
                "The comment was not posted",
                "Le commentaire n’a pas été publié"
            ),
            forget(body),
        );
    };
    let review = move |verdict: PrVerdict, head: String| {
        let Some(body) = text.try_get_untracked() else {
            return;
        };
        let (doing, said) = match verdict {
            PrVerdict::Approve => (
                Doing::Approve,
                tf!(
                    "Pull request #{number} approved",
                    "Pull request #{number} approuvée"
                ),
            ),
            _ => (
                Doing::RequestChanges,
                t!("Changes requested", "Modifications demandées").into(),
            ),
        };
        act.send(
            doing,
            {
                let body = body.clone();
                move |thread_id| PrReviewAdd {
                    thread_id,
                    number,
                    verdict,
                    body,
                    head,
                }
            },
            said,
            t!(
                "The review was not sent",
                "La relecture n’a pas été envoyée"
            ),
            forget(body),
        );
    };
    let ask_approve = move |_| {
        let Some(head) = head.get_untracked() else {
            return;
        };
        let body = if text.with_untracked(|text| text.trim().is_empty()) {
            t!(
                "Your approval is posted on GitHub without a comment. The repository may then let it be merged.",
                "Votre approbation est publiée sur GitHub sans commentaire. Le dépôt peut alors autoriser la fusion."
            )
        } else {
            t!(
                "Your approval is posted on GitHub with your comment. The repository may then let it be merged.",
                "Votre approbation est publiée sur GitHub avec votre commentaire. Le dépôt peut alors autoriser la fusion."
            )
        };
        app.ui.ask(
            Question::new(tf!("Approve #{number}?", "Approuver #{number} ?"), body),
            vec![Choice::primary(t!("Approve", "Approuver"), move || {
                review(PrVerdict::Approve, head.clone());
            })],
        );
    };
    let problem = Memo::new(move |_| text.with(|text| too_long(text)));
    let held = move || act.is_held() || problem.with(Option::is_some);
    let is_blank = Memo::new(move |_| text.with(|text| text.trim().is_empty()));
    let no_text = Signal::derive(move || held() || is_blank.get());
    view! {
        <Show when=move || app.shell.full_access()>
            <section class="request-answer">
                <label>
                    <span>{t!("Your answer", "Votre réponse")}</span>
                    <textarea
                        class="input" rows="3" dir="auto"
                        placeholder={t!("Posted on GitHub with the account of the server", "Publiée sur GitHub avec le compte du serveur")}
                        prop:value=text
                        on:input=move |event| write(event_target_value(&event))
                    ></textarea>
                </label>
                {move || problem.get().map(|why| view! { <p class="note-error" role="alert">{why}</p> })}
                <div class="request-links">
                    <Button size=Size::Sm busy=act.is(Doing::Comment) disabled=no_text on:click=comment>
                        {t!("Comment", "Commenter")}
                    </Button>
                    <Show when=move || head.with(Option::is_some)>
                        <Button
                            size=Size::Sm busy=act.is(Doing::RequestChanges) disabled=no_text
                            on:click=move |_| if let Some(head) = head.get_untracked() {
                                review(PrVerdict::RequestChanges, head);
                            }
                        >{t!("Request changes", "Demander des modifications")}</Button>
                        <Button
                            size=Size::Sm busy=act.is(Doing::Approve)
                            disabled=Signal::derive(held) on:click=ask_approve
                        >{t!("Approve", "Approuver")}</Button>
                    </Show>
                </div>
            </section>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::super::pull_request::tests::detail;
    use super::*;

    fn ready() -> PrDetail {
        PrDetail {
            head_sha: "abc".into(),
            mergeable: Mergeable::Mergeable,
            ..detail(PrState::Open, ReviewDecision::None, &[])
        }
    }

    fn check(status: CheckStatus) -> PrCheck {
        PrCheck {
            name: "test".into(),
            status,
            started_at: None,
            completed_at: None,
            url: None,
        }
    }

    #[test]
    fn a_merge_says_what_is_in_its_way() {
        assert_eq!(obstacle(&ready()), None);
        // GitHub still computes it: the server asks again, and GitHub decides.
        let unknown = PrDetail {
            mergeable: Mergeable::Unknown,
            ..ready()
        };
        assert_eq!(obstacle(&unknown), None);
        let mut draft = ready();
        draft.pr.state = PrState::Draft;
        assert!(obstacle(&draft).unwrap().contains("draft"));
        let conflicting = PrDetail {
            mergeable: Mergeable::Conflicting,
            ..ready()
        };
        assert!(obstacle(&conflicting).unwrap().contains("conflicts"));
        let headless = PrDetail {
            head_sha: String::new(),
            ..ready()
        };
        assert!(obstacle(&headless).unwrap().contains("Refresh"));
    }

    #[test]
    fn a_merge_warns_about_checks_and_reviews() {
        assert!(warnings(&ready()).is_empty());
        let fine = PrDetail {
            review: ReviewDecision::Approved,
            checks: vec![check(CheckStatus::Passed), check(CheckStatus::Skipped)],
            ..ready()
        };
        assert!(warnings(&fine).is_empty());
        let one = PrDetail {
            checks: vec![check(CheckStatus::Failed)],
            ..ready()
        };
        assert_eq!(warnings(&one), ["1 check did not pass."]);
        let all = PrDetail {
            review: ReviewDecision::ChangesRequested,
            checks: vec![
                check(CheckStatus::Failed),
                check(CheckStatus::Cancelled),
                check(CheckStatus::Queued),
            ],
            ..ready()
        };
        assert_eq!(
            warnings(&all),
            [
                "2 checks did not pass.",
                "Checks are still running.",
                "A reviewer asked for changes."
            ]
        );
    }

    #[test]
    fn only_the_open_work_of_others_is_reviewed() {
        assert_eq!(reviewed_head(&ready()).as_deref(), Some("abc"));
        let own = PrDetail {
            own: true,
            ..ready()
        };
        assert_eq!(reviewed_head(&own), None);
        for state in [PrState::Merged, PrState::Closed, PrState::Unknown] {
            let mut over = ready();
            over.pr.state = state;
            assert_eq!(reviewed_head(&over), None, "{state:?}");
        }
        let headless = PrDetail {
            head_sha: String::new(),
            ..ready()
        };
        assert_eq!(reviewed_head(&headless), None);
    }

    #[test]
    fn a_text_is_measured_in_characters() {
        let most = "é".repeat(MAX_PR_TEXT);
        assert_eq!(too_long(&format!("  {most}\n")), None);
        assert!(too_long(&format!("{most}a")).is_some());
    }

    #[test]
    fn a_choice_that_the_settings_make_too_follows_them() {
        assert_eq!(choice(true, true), None);
        assert_eq!(choice(false, false), None);
        assert_eq!(choice(true, false), Some(true));
        assert_eq!(choice(false, true), Some(false));
    }

    #[test]
    fn the_hint_says_what_wakes_the_agent() {
        let mut settings = Settings::default();
        assert!(watch_hint(&settings, false).contains("when a check fails, or"));
        assert!(!watch_hint(&settings, true).contains("check fails"));
        settings.wake_on_reviews = false;
        assert!(watch_hint(&settings, true).contains("do not wake"));
        settings.wake_on_checks = false;
        assert!(watch_hint(&settings, true).contains("both off"));
    }

    #[test]
    fn a_method_of_a_newer_server_is_not_offered() {
        assert!(method_words(MergeMethod::Unknown).is_none());
        assert!(method_words(MergeMethod::Squash).is_some());
    }
}
