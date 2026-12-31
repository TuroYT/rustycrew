//! Asks whether a folder can be trusted before it becomes a project. The server decides what
//! needs an answer and refuses to open a folder without one: this only puts the question.

use crate::app::App;
use crate::ui::{Choice, Question};
use futures_channel::oneshot;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::UntrustedFolder;
use rustycrew_proto::rpc::{FoldersUntrusted, TRUST_LIMIT};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// What the person said yes to, by the path it was asked with.
pub type Trusted = HashMap<String, UntrustedFolder>;

/// Asks the server which of these folders need a question, and puts it. `None` is a no.
pub async fn ask_about(app: App, paths: &[String]) -> Option<Trusted> {
    let mut trusted = Trusted::new();
    let mut folders = Vec::new();
    for some in paths.chunks(TRUST_LIMIT) {
        let call = FoldersUntrusted {
            paths: some.to_vec(),
        };
        let told = app.net.call(call).await;
        // An older server cannot tell. A newer one refuses a yes that misses something.
        let told = told.unwrap_or_else(|_| some.iter().map(|path| Some(at(path))).collect());
        for (path, folder) in some.iter().zip(told) {
            if let Some(folder) = folder {
                folders.push(folder.clone());
                trusted.insert(path.clone(), folder);
            }
        }
    }
    ask(app, &folders).await.then_some(trusted)
}

/// Whether the person trusts all of these folders. Closing the question is a no.
pub async fn ask(app: App, folders: &[UntrustedFolder]) -> bool {
    if folders.is_empty() {
        return true;
    }
    let (answer, answered) = oneshot::channel();
    let answer = Arc::new(Mutex::new(Some(answer)));
    // The question holds the only sender: once it is gone without a yes, the wait is over.
    let yes = move || {
        if let Some(answer) = answer.lock().ok().and_then(|mut answer| answer.take()) {
            let _ = answer.send(());
        }
    };
    let choice = Choice::primary(t!("Trust and add", "Faire confiance et ajouter"), yes);
    app.ui.ask(question(folders), vec![choice]);
    answered.await.is_ok()
}

fn question(folders: &[UntrustedFolder]) -> Question {
    let one = folders.len() == 1;
    let title = if one {
        t!(
            "Do you trust this folder?",
            "Faites-vous confiance à ce dossier ?"
        )
    } else {
        t!(
            "Do you trust these folders?",
            "Faites-vous confiance à ces dossiers ?"
        )
    };
    let mut body = if one {
        t!(
            "Once you add it, files in this folder can start programs on the computer that runs RustyCrew: git settings, agent settings, scripts. Only add it if you know where it comes from.",
            "Une fois le dossier ajouté, ses fichiers peuvent lancer des programmes sur l’ordinateur où tourne RustyCrew : réglages Git, réglages d’agent, scripts. Ne l’ajoutez que si vous savez d’où il vient."
        )
    } else {
        t!(
            "Once you add them, files in these folders can start programs on the computer that runs RustyCrew: git settings, agent settings, scripts. Only add them if you know where they come from.",
            "Une fois les dossiers ajoutés, leurs fichiers peuvent lancer des programmes sur l’ordinateur où tourne RustyCrew : réglages Git, réglages d’agent, scripts. Ne les ajoutez que si vous savez d’où ils viennent."
        )
    }
    .to_owned();
    for folder in folders {
        let Some(repository) = &folder.repository else {
            continue;
        };
        body.push_str("\n\n");
        body.push_str(&if one {
            tf!(
                "Git will use a repository outside of it: {repository}",
                "Git utilisera un dépôt situé ailleurs : {repository}"
            )
        } else {
            let path = &folder.path;
            tf!(
                "For {path}, git will use a repository outside of it: {repository}",
                "Pour {path}, Git utilisera un dépôt situé ailleurs : {repository}"
            )
        });
    }
    Question::new(title, body)
        .about(folders.iter().map(|folder| folder.path.clone()))
        .refuse(t!("Do not add", "Ne pas ajouter"))
}

/// A folder without anything more known of it.
fn at(path: impl Into<String>) -> UntrustedFolder {
    UntrustedFolder {
        path: path.into(),
        repository: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_shows_a_repository_outside() {
        let inside = at("/a");
        let outside = UntrustedFolder {
            repository: Some("/elsewhere".into()),
            ..at("/b")
        };
        let body = |folders: &[UntrustedFolder]| question(folders).body;
        assert!(!body(std::slice::from_ref(&inside)).contains("outside of it"));
        let one = body(std::slice::from_ref(&outside));
        assert!(one.ends_with("outside of it: /elsewhere"), "{one}");
        let two = body(&[inside, outside]);
        assert!(
            two.contains("For /b,") && two.ends_with(": /elsewhere"),
            "{two}"
        );
        assert!(!two.contains("For /a,"), "{two}");
    }
}
