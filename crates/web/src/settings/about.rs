//! Settings: about.

use super::controls::{Block, Row, Words};
use crate::app::use_app;
use crate::state::shell::ServerInfo;
use crate::ui::{Button, Icon, copy};
use leptos::prelude::*;
use rustycrew_i18n::{Text, common, t, text};
use rustycrew_proto::{Access, PROTOCOL_VERSION};

fn access_label(access: Access) -> &'static str {
    match access {
        Access::Full => t!("Full access", "Accès complet"),
        Access::ReadOnly => t!("Read-only", "Lecture seule"),
    }
}

/// The lines people paste into a bug report.
fn report(server: &ServerInfo, page: &str, browser: &str) -> String {
    format!(
        "RustyCrew {} (protocol {PROTOCOL_VERSION})\nServer: {}\nAddress: {page}\nAccess: {}\nBrowser: {browser}",
        server.version,
        server.name,
        access_label(server.access),
    )
}

fn browser() -> String {
    window().navigator().user_agent().unwrap_or_default()
}

/// What RustyCrew is, and where it comes from. The one place of the product that names T3 Code, with
/// the import from it.
const ORIGIN: Text = text!(
    "RustyCrew is an unofficial Rust transcription of T3 Code, which is published under the MIT licence. It is not affiliated with the authors of T3 Code.",
    "RustyCrew est une transcription non officielle en Rust de T3 Code, publié sous licence MIT. Il n’est pas affilié aux auteurs de T3 Code."
);

/// Where everything is on a server of either system.
fn data_folder(windows: bool) -> &'static str {
    if windows {
        t!(
            r"Conversations, attachments and worktrees are kept in %RUSTYCREW_HOME%, or else in %LOCALAPPDATA%\rustycrew on the server.",
            r"Les conversations, les pièces jointes et les worktrees sont conservés dans %RUSTYCREW_HOME%, sinon dans %LOCALAPPDATA%\rustycrew sur le serveur."
        )
    } else {
        t!(
            "Conversations, attachments and worktrees are kept in $RUSTYCREW_HOME, or else in $XDG_DATA_HOME/rustycrew, or else in ~/.local/share/rustycrew on the server.",
            "Les conversations, les pièces jointes et les worktrees sont conservés dans $RUSTYCREW_HOME, sinon dans $XDG_DATA_HOME/rustycrew, sinon dans ~/.local/share/rustycrew sur le serveur."
        )
    }
}

/// One line of facts: a name and its value, in the look of a settings row.
#[component]
fn Fact(
    label: &'static str,
    #[prop(into)] value: Signal<String>,
    #[prop(optional)] mono: bool,
) -> impl IntoView {
    let words = Words::Text {
        title: Signal::stored(label.to_owned()),
        hint: Signal::stored(String::new()),
    };
    view! {
        <Row words>
            <span class="about-value" class:mono=mono dir="auto">{move || value.get()}</span>
        </Row>
    }
}

/// Version, server address and data folder. Data: `Shell::server`.
#[component]
pub fn About() -> impl IntoView {
    let app = use_app();
    let server = Memo::new(move |_| app.shell.server.get());
    let text = move |read: fn(&ServerInfo) -> String| {
        Signal::derive(move || server.get().map(|server| read(&server)).unwrap_or_default())
    };
    let report_text = move || {
        server
            .get()
            .map(|server| report(&server, &app.address(), &browser()))
    };
    view! {
        <Block title="RustyCrew">
            <p class="srow-plain" data-about-origin="">{ORIGIN.get()}</p>
        </Block>
        <Block title={t!("This installation", "Cette installation")}>
            <Fact label={t!("Version", "Version")} value=text(|s| s.version.clone())/>
            <Fact label={t!("Protocol", "Protocole")} value=PROTOCOL_VERSION.to_string()/>
            <Fact label={t!("Server", "Serveur")} value=text(|s| s.name.clone())/>
            <Fact label={common::ADDRESS.get()} value=Signal::derive(move || app.address()) mono=true/>
            <Fact label={t!("This device", "Cet appareil")} value=text(|s| access_label(s.access).to_owned())/>
            <Fact label={t!("Server user's home", "Dossier personnel de l’utilisateur du serveur")} value=text(|s| s.home.clone()) mono=true/>
        </Block>
        <Block title={t!("Updates", "Mises à jour")}>
            <crate::host::UpdateRows/>
        </Block>
        <p class="note">
            {move || data_folder(app.shell.is_on_windows())}
        </p>
        <div class="about-copy">
            <Button
                icon=Icon::Copy disabled=Signal::derive(move || report_text().is_none())
                on:click=move |_| {
                    if let Some(text) = report_text() {
                        copy(app, text, common::DETAILS.get());
                    }
                }
            >
                {t!("Copy details for a bug report", "Copier les détails pour un rapport de bug")}
            </Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_is_stated_plainly() {
        assert!(ORIGIN.en.contains("unofficial") && ORIGIN.en.contains("MIT"));
        assert!(ORIGIN.en.contains("not affiliated"));
    }

    #[test]
    fn the_report_names_everything_needed_to_reproduce() {
        let server = ServerInfo {
            name: "laptop".into(),
            version: "0.3.1".into(),
            boot_id: "b".into(),
            home: "/home/u".into(),
            access: Access::ReadOnly,
        };
        let text = report(&server, "http://127.0.0.1:4577", "Firefox");
        for part in [
            "0.3.1",
            "laptop",
            "http://127.0.0.1:4577",
            "Read-only",
            "Firefox",
            &format!("protocol {PROTOCOL_VERSION}"),
        ] {
            assert!(text.contains(part), "{part} missing from {text}");
        }
        assert!(
            !text.contains("/home/u"),
            "paths of the server are not part of the report"
        );
    }
}
