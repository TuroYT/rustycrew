//! What quitting would lose, and the question about it.

use rustycrew_i18n::{Text, t, text};
use tao::window::Window;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Losses {
    /// Threads whose agent ends with our server.
    pub working: usize,
    /// The page has changes to files that were not saved.
    pub unsaved: bool,
}

impl Losses {
    /// What to ask before quitting. `None` when nothing is lost.
    fn question(self) -> Option<String> {
        let agents = match self.working {
            0 => None,
            1 => Some(
                t!(
                    "An agent is still working. Quitting stops it.",
                    "Un agent travaille encore. Quitter l’arrête."
                )
                .to_owned(),
            ),
            many => Some(t!(
                format!("{many} agents are still working. Quitting stops them."),
                format!("{many} agents travaillent encore. Quitter les arrête.")
            )),
        };
        let files = self.unsaved.then(|| {
            t!(
                "You have changes to files that are not saved. Quitting loses them.",
                "Des fichiers ont des modifications non enregistrées. Quitter les perd."
            )
            .into()
        });
        let parts: Vec<String> = agents.into_iter().chain(files).collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}

/// Asks if there is a reason to, then calls `answer` with whether to quit.
pub fn confirm(window: &Window, losses: Losses, answer: impl Fn(bool) + Send + 'static) {
    match losses.question() {
        Some(question) => ask(window, &question, answer),
        None => answer(true),
    }
}

const TITLE: Text = text!("Quit RustyCrew?", "Quitter RustyCrew ?");
const QUIT: Text = text!("Quit", "Quitter");
const CANCEL: Text = text!("Cancel", "Annuler");

#[cfg(target_os = "linux")]
fn ask(window: &Window, question: &str, answer: impl Fn(bool) + 'static) {
    use gtk::prelude::*;
    use tao::platform::unix::WindowExtUnix;

    let dialog = gtk::MessageDialog::builder()
        .transient_for(window.gtk_window())
        .modal(true)
        .message_type(gtk::MessageType::Question)
        .text(TITLE.get())
        .secondary_text(question)
        .build();
    dialog.add_button(CANCEL.get(), gtk::ResponseType::Cancel);
    let quit = dialog.add_button(QUIT.get(), gtk::ResponseType::Accept);
    quit.style_context().add_class("destructive-action");
    dialog.set_default_response(gtk::ResponseType::Cancel);
    dialog.connect_response(move |dialog, response| {
        dialog.close();
        answer(response == gtk::ResponseType::Accept);
    });
    dialog.show_all();
}

#[cfg(target_os = "macos")]
fn ask(window: &Window, question: &str, answer: impl Fn(bool) + 'static) {
    answer(is_quit(&dialog(window, question).show()));
}

/// On a thread of its own, so that the window goes on meanwhile.
#[cfg(windows)]
fn ask(window: &Window, question: &str, answer: impl Fn(bool) + Send + 'static) {
    let dialog = dialog(window, question);
    std::thread::spawn(move || answer(is_quit(&dialog.show())));
}

#[cfg(not(target_os = "linux"))]
fn dialog(window: &Window, question: &str) -> rfd::MessageDialog {
    use rfd::{MessageButtons, MessageDialog, MessageLevel};
    MessageDialog::new()
        .set_parent(window)
        .set_level(MessageLevel::Warning)
        .set_title(TITLE.get())
        .set_description(question)
        .set_buttons(MessageButtons::OkCancelCustom(
            QUIT.get().into(),
            CANCEL.get().into(),
        ))
}

#[cfg(not(target_os = "linux"))]
fn is_quit(answer: &rfd::MessageDialogResult) -> bool {
    use rfd::MessageDialogResult::{Custom, Ok};
    match answer {
        Ok => true,
        Custom(button) => button == QUIT.get(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_only_asks_when_something_is_lost() {
        let question = |working, unsaved| Losses { working, unsaved }.question();
        assert_eq!(question(0, false), None);
        assert!(question(1, false).unwrap().starts_with("An agent is"));
        assert!(question(2, false).unwrap().starts_with("2 agents are"));
        assert!(question(0, true).unwrap().starts_with("You have changes"));
        assert_eq!(question(2, true).unwrap().lines().count(), 3);
    }
}
