//! What the HTTP requests of every [`super::link::Link`] share: paths, and the reading of answers.

use rustycrew_i18n::t;
use rustycrew_proto::*;
use serde::de::DeserializeOwned;

pub const ATTACHMENTS: &str = "/api/attachments";

/// Where a file named `name` is sent.
pub fn upload_path(name: &str) -> String {
    format!("{ATTACHMENTS}?name={}", crate::router::encode(name))
}

/// What was asked, for the words of a failure that the server did not explain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Pair,
    Upload,
    Other,
}

/// Reads an answer. Status 0 means that there was none.
pub fn answer<T: DeserializeOwned>(
    status: u16,
    body: &str,
    purpose: Purpose,
) -> Result<T, RpcError> {
    if !(200..300).contains(&status) {
        return Err(failure(status, body, purpose));
    }
    serde_json::from_str(body).map_err(|_| unreadable())
}

/// The server's own words when it sent some, else a plain reading of the status.
pub fn failure(status: u16, body: &str, purpose: Purpose) -> RpcError {
    serde_json::from_str(body).unwrap_or_else(|_| status_error(status, purpose))
}

pub fn unreadable() -> RpcError {
    RpcError::new(
        ErrorCode::Internal,
        t!(
            "The server sent an answer this page does not understand. Reload the page.",
            "Le serveur a envoyé une réponse que cette page ne comprend pas. Rechargez la page."
        ),
    )
}

pub fn unreachable() -> RpcError {
    RpcError::new(
        ErrorCode::External,
        t!(
            "The server did not answer. Check that RustyCrew is running, then try again.",
            "Le serveur n’a pas répondu. Vérifiez que RustyCrew est lancé, puis réessayez."
        ),
    )
}

fn status_error(status: u16, purpose: Purpose) -> RpcError {
    let (code, message) = match (status, purpose) {
        (0, Purpose::Upload) => (
            ErrorCode::External,
            t!("The upload did not go through. Check that RustyCrew is running, and that this is a file, not a folder.", "L’envoi a échoué. Vérifiez que RustyCrew est lancé, et qu’il s’agit d’un fichier et non d’un dossier.").to_owned(),
        ),
        (0, _) => return unreachable(),
        (401, Purpose::Pair) => (
            ErrorCode::Forbidden,
            t!("The code is wrong, already used or expired. Create a new one.", "Le code est faux, déjà utilisé ou expiré. Créez-en un autre.").to_owned(),
        ),
        (401 | 403, Purpose::Upload) => (
            ErrorCode::Forbidden,
            t!("This device may not attach files.", "Cet appareil n’a pas le droit de joindre des fichiers.").to_owned(),
        ),
        (401 | 403, _) => (
            ErrorCode::Forbidden,
            t!("This device may not do that.", "Cet appareil n’a pas le droit de faire ça.").to_owned(),
        ),
        (404, _) => (
            ErrorCode::NotFound,
            t!("The server does not have this any more.", "Le serveur n’a plus cet élément.").to_owned(),
        ),
        (408, _) => (
            ErrorCode::Invalid,
            t!("The upload was interrupted. Try again.", "L’envoi a été interrompu. Réessayez.").to_owned(),
        ),
        (413, _) => (
            ErrorCode::Invalid,
            {
                let most = MAX_ATTACHMENT_BYTES / 1024 / 1024;
                t!(
                    format!("Files can be up to {most} MB."),
                    format!("Les fichiers sont limités à {most} Mo.")
                )
            },
        ),
        (429, _) => (
            ErrorCode::Conflict,
            t!("Too many attempts. Wait a minute, then try again.", "Trop de tentatives. Attendez une minute, puis réessayez.").to_owned(),
        ),
        (other, _) => (
            ErrorCode::Internal,
            t!(
                format!("The server answered with error {other}."),
                format!("Le serveur a répondu avec l’erreur {other}.")
            ),
        ),
    };
    RpcError::new(code, message)
}

/// What this browser calls itself, such as `Firefox on Android`.
pub fn device_name() -> String {
    let agent = web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .unwrap_or_default();
    describe(&agent)
}

/// `Firefox on Android`, from a user agent string.
fn describe(agent: &str) -> String {
    // Order matters: Edge and Opera also say Chrome, and Chrome also says Safari.
    let browser = [
        ("Firefox/", "Firefox"), // not translated
        ("FxiOS/", "Firefox"),   // not translated
        ("Edg", "Edge"),         // not translated
        ("OPR/", "Opera"),       // not translated
        ("CriOS/", "Chrome"),    // not translated
        ("Chrome/", "Chrome"),   // not translated
        ("Safari/", "Safari"),   // not translated
    ];
    // Android also says Linux, and iPhones also say Mac OS X.
    let system = [
        ("Android", "Android"), // not translated
        ("iPhone", "iPhone"),   // not translated
        ("iPad", "iPad"),       // not translated
        ("Windows", "Windows"), // not translated
        ("Mac OS X", "Mac"),    // not translated
        ("CrOS", "ChromeOS"),   // not translated
        ("Linux", "Linux"),     // not translated
    ];
    let find = |names: &[(&str, &'static str)], other| {
        names
            .iter()
            .find(|(token, _)| agent.contains(token))
            .map_or(other, |(_, name)| *name)
    };
    // not translated: the server stores the name of the device
    let browser = find(&browser, "Browser");
    match find(&system, "") {
        "" => browser.to_owned(),
        system => format!("{browser} on {system}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_named_after_browser_and_system() {
        for (agent, expected) in [
            (
                "Mozilla/5.0 (Android 16; Mobile; rv:147.0) Gecko/147.0 Firefox/147.0",
                "Firefox on Android",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36 Edg/144.0.0.0",
                "Edge on Windows",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1",
                "Safari on iPhone",
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36",
                "Chrome on Linux",
            ),
            ("", "Browser"),
        ] {
            assert_eq!(describe(agent), expected);
        }
    }

    const FILE: &str = r#"{"id":"att-1","name":"a.txt","mime":"text/plain","size":3}"#;

    fn uploaded(status: u16, body: &str) -> Result<Attachment, RpcError> {
        answer(status, body, Purpose::Upload)
    }

    #[test]
    fn a_good_answer_is_the_attachment() {
        let file = uploaded(200, FILE).unwrap();
        assert_eq!((file.id.as_str(), file.size), ("att-1", 3));
        assert!(uploaded(299, FILE).is_ok());
        assert_eq!(uploaded(300, FILE).unwrap_err().code, ErrorCode::Internal);
    }

    #[test]
    fn a_success_that_cannot_be_read_is_an_error_not_a_panic() {
        for body in ["", "{}", "x"] {
            assert_eq!(uploaded(200, body), Err(unreadable()));
        }
    }

    #[test]
    fn the_servers_own_words_are_kept() {
        let body = r#"{"code":"invalid","message":"This file is empty."}"#;
        let error = uploaded(400, body).unwrap_err();
        assert_eq!(error.message, "This file is empty.");
    }

    #[test]
    fn other_failures_get_a_plain_reading_of_the_status() {
        let why = |status, purpose| failure(status, "<html>", purpose);
        let too_big = why(413, Purpose::Upload);
        assert_eq!(too_big.message, "Files can be up to 20 MB.");
        assert!(why(500, Purpose::Other).message.contains("error 500"));
        assert!(why(401, Purpose::Pair).message.contains("code"));
        assert_eq!(
            why(401, Purpose::Other).message,
            why(403, Purpose::Other).message
        );
        // No status at all: the request never got an answer.
        assert_eq!(why(0, Purpose::Other), unreachable());
        assert_eq!(why(0, Purpose::Upload).code, ErrorCode::External);
    }

    #[test]
    fn names_of_files_are_escaped() {
        assert_eq!(upload_path("a&b é"), "/api/attachments?name=a%26b%20%C3%A9");
    }
}
