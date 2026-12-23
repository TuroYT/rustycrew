//! Files sent with a message. Styles: `styles/composer.css`.

use crate::net::http::attachment_url;
use leptos::prelude::*;
use rustycrew_proto::Attachment;

/// The files already uploaded with [`crate::net::http::upload`], with a way to drop each.
#[component]
pub fn Attachments(
    /// Their ids go into `MessageInput::attachments`.
    files: RwSignal<Vec<Attachment>>,
) -> impl IntoView {
    view! {
        <ul class="attachments">
            <For each=move || files.get() key=|file| file.id.clone() let:file>
                <li><a href=attachment_url(&file.id) target="_blank">{file.name}</a></li>
            </For>
        </ul>
    }
}
