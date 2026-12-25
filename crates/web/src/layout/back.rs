//! The back gesture of the Android app: closes what lies on top, then goes from a thread to the
//! list of threads. From there the app itself takes it.

use super::Frame;
use super::details::Details;
use leptos::prelude::*;

/// What one gesture does, once no menu or dialog is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    CloseModal,
    ClosePanel,
    CloseDetails,
    ShowThreads,
}

/// What is on screen, from the top.
#[derive(Clone, Copy, Debug, Default)]
struct Screen {
    modal: bool,
    phone: bool,
    threads: bool,
    /// The panel hides the conversation or a part of it.
    panel: bool,
    details: bool,
}

fn step(screen: Screen) -> Option<Step> {
    match screen {
        Screen { modal: true, .. } => Some(Step::CloseModal),
        Screen {
            phone: true,
            threads: true,
            ..
        } => None,
        Screen { panel: true, .. } => Some(Step::ClosePanel),
        Screen { details: true, .. } => Some(Step::CloseDetails),
        Screen { phone: true, .. } => Some(Step::ShowThreads),
        _ => None,
    }
}

/// Only in the app: a browser goes back by itself.
pub fn follow(frame: Frame) {
    let Some(phone) = crate::phone::get() else {
        return;
    };
    let app = frame.app;
    let next = Memo::new(move |_| {
        step(Screen {
            modal: frame.has_modal(),
            phone: frame.phone.get(),
            threads: app.ui.nav_open.get(),
            panel: frame.narrow.get() && frame.panel_shown(),
            details: frame.details.get() == Some(Details::Over),
        })
    });
    let back = move |()| match next.get_untracked() {
        Some(Step::CloseModal) => app.router.close_modal(),
        Some(Step::ClosePanel) => app.panels.update_current(|panel| panel.open = false),
        Some(Step::CloseDetails) => {
            app.commands.run("details.toggle");
        }
        Some(Step::ShowThreads) => app.ui.nav_open.set(true),
        None => {}
    };
    phone.on_back(
        Signal::derive(move || next.with(Option::is_some)),
        Callback::new(back),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_closes_from_the_top_and_stops_at_the_threads() {
        let all = Screen {
            modal: true,
            phone: true,
            threads: false,
            panel: true,
            details: true,
        };
        let without_modal = Screen {
            modal: false,
            ..all
        };
        assert_eq!(step(all), Some(Step::CloseModal));
        assert_eq!(step(without_modal), Some(Step::ClosePanel));
        let details = Screen {
            panel: false,
            ..without_modal
        };
        assert_eq!(step(details), Some(Step::CloseDetails));
        let thread = Screen {
            details: false,
            ..details
        };
        assert_eq!(step(thread), Some(Step::ShowThreads));
        let threads = Screen {
            threads: true,
            ..without_modal
        };
        assert_eq!(step(threads), None);
    }

    #[test]
    fn a_wide_screen_has_no_list_to_go_back_to() {
        assert_eq!(step(Screen::default()), None);
        let panel = Screen {
            panel: true,
            threads: true,
            ..Screen::default()
        };
        assert_eq!(step(panel), Some(Step::ClosePanel));
    }
}
