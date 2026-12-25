//! What quitting would lose, and the question about it.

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
            1 => Some("An agent is still working. Quitting stops it.".to_owned()),
            many => Some(format!(
                "{many} agents are still working. Quitting stops them."
            )),
        };
        let files = self
            .unsaved
            .then(|| "You have changes to files that are not saved. Quitting loses them.".into());
        let parts: Vec<String> = agents.into_iter().chain(files).collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}

/// Asks if there is a reason to, then calls `answer` with whether to quit.
pub fn confirm(window: &Window, losses: Losses, answer: impl Fn(bool) + 'static) {
    match losses.question() {
        Some(question) => ask(window, &question, answer),
        None => answer(true),
    }
}

const TITLE: &str = "Quit RustyCrew?";

#[cfg(target_os = "linux")]
fn ask(window: &Window, question: &str, answer: impl Fn(bool) + 'static) {
    use gtk::prelude::*;
    use tao::platform::unix::WindowExtUnix;

    let dialog = gtk::MessageDialog::builder()
        .transient_for(window.gtk_window())
        .modal(true)
        .message_type(gtk::MessageType::Question)
        .text(TITLE)
        .secondary_text(question)
        .build();
    dialog.add_button("Cancel", gtk::ResponseType::Cancel);
    let quit = dialog.add_button("Quit", gtk::ResponseType::Accept);
    quit.style_context().add_class("destructive-action");
    dialog.set_default_response(gtk::ResponseType::Cancel);
    dialog.connect_response(move |dialog, response| {
        dialog.close();
        answer(response == gtk::ResponseType::Accept);
    });
    dialog.show_all();
}

#[cfg(not(target_os = "linux"))]
fn ask(window: &Window, question: &str, answer: impl Fn(bool) + 'static) {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

    let quit = "Quit".to_owned();
    let result = MessageDialog::new()
        .set_parent(window)
        .set_level(MessageLevel::Warning)
        .set_title(TITLE)
        .set_description(question)
        .set_buttons(MessageButtons::OkCancelCustom(
            quit.clone(),
            "Cancel".into(),
        ))
        .show();
    answer(match result {
        MessageDialogResult::Ok => true,
        MessageDialogResult::Custom(button) => button == quit,
        _ => false,
    });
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
