//! Settings: about.

use crate::app::use_app;
use crate::state::shell::ServerInfo;
use crate::ui::{Button, Icon, copy};
use leptos::prelude::*;
use rustycrew_proto::{Access, PROTOCOL_VERSION};

fn access_label(access: Access) -> &'static str {
    match access {
        Access::Full => "Full access",
        Access::ReadOnly => "Read-only",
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

fn page_address() -> String {
    window().location().origin().unwrap_or_default()
}

fn browser() -> String {
    window().navigator().user_agent().unwrap_or_default()
}

/// Version, server address and data folder. Data: `Shell::server`.
#[component]
pub fn About() -> impl IntoView {
    let app = use_app();
    let server = Memo::new(move |_| app.shell.server.get());
    let rows = move || {
        server.get().map(|server| {
            let address = page_address();
            let text = report(&server, &address, &browser());
            view! {
                <dl class="about">
                    <dt>"Version"</dt>
                    <dd>{server.version.clone()}</dd>
                    <dt>"Protocol"</dt>
                    <dd>{PROTOCOL_VERSION}</dd>
                    <dt>"Server"</dt>
                    <dd dir="auto">{server.name.clone()}</dd>
                    <dt>"Address"</dt>
                    <dd class="mono">{address}</dd>
                    <dt>"This device"</dt>
                    <dd>{access_label(server.access)}</dd>
                    <dt>"Server user's home"</dt>
                    <dd class="mono">{server.home.clone()}</dd>
                </dl>
                <p class="note">
                    "Conversations, attachments and worktrees are kept in $RUSTYCREW_HOME, or else in $XDG_DATA_HOME/rustycrew, or else in ~/.local/share/rustycrew on the server."
                </p>
                <Button icon=Icon::Copy on:click=move |_| copy(app, text.clone(), "Details")>
                    "Copy details for a bug report"
                </Button>
            }
        })
    };
    view! { {rows} }
}

#[cfg(test)]
mod tests {
    use super::*;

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
