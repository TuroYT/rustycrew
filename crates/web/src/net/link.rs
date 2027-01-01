//! What the client needs from the way that leads to a machine, whatever that way is.

use super::http;
use futures_util::future::{AbortHandle, LocalBoxFuture, abortable};
use futures_util::stream::LocalBoxStream;
use rustycrew_proto::*;
use std::rc::Rc;
use web_sys::Blob;

/// Work that stops, with what it holds in the browser, when it is dropped.
pub type Task<T> = LocalBoxFuture<'static, T>;

/// A way to a machine. Its calls start when they are awaited, and dropping them gives them up.
pub trait Link {
    /// Opens the connection. The first frame is a `Hello`, which the caller checks.
    fn connect(&self) -> Task<Result<Channel, Refusal>>;
    /// Whether a lost connection comes back without waiting before the next [`Self::connect`].
    fn returns_by_itself(&self) -> bool {
        false
    }
    /// Makes this device known to the machine.
    fn pair(&self, code: &str) -> Task<Result<(), RpcError>>;
    /// Makes the machine forget this device.
    fn log_out(&self) -> Task<Result<(), RpcError>>;
    /// Sends a file for a message. `sent` is told how many bytes left so far.
    fn upload(
        &self,
        name: &str,
        file: &Blob,
        sent: Box<dyn Fn(u64)>,
    ) -> Task<Result<Attachment, RpcError>>;
    /// Reads a file of the machine. The type of the blob is what the machine says it is:
    /// see [`super::content`] before showing it.
    fn fetch(&self, content: &Content) -> Task<Result<Blob, RpcError>>;
    /// Where the page itself can load a file from, in parts if it likes. `None` when only
    /// [`Self::fetch`] gets it.
    fn address(&self, _content: &Content) -> Option<String> {
        None
    }
}

/// An open connection. Its frames end with it.
pub struct Channel {
    pub outbox: Rc<dyn Outbox>,
    pub frames: LocalBoxStream<'static, ServerFrame>,
}

/// Where calls go out.
pub trait Outbox {
    /// Sends one `ClientFrame` as JSON. False when the connection is gone.
    fn send(&self, frame: &str) -> bool;
    fn close(&self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The machine does not know this device, or no longer.
    Unpaired,
    /// They cannot talk until this side is updated.
    Incompatible(Side),
    /// The machine knows this device, and its rule for browsers through Connect keeps it out.
    Barred,
    /// No usable answer. The machine is down, or something else listens there.
    Unreachable,
    /// Not reached, for a reason the user can read. The link tries again by itself after this.
    Later { wait_ms: u32, problem: String },
}

/// A file that the machine serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Attachment(AttachmentId),
    ProjectIcon(ProjectId),
    /// A picture, video or sound of a thread's workspace.
    Media {
        thread: ThreadId,
        path: String,
        /// Makes the address of a changed file a new one.
        modified: u64,
    },
    /// A page of a PDF of a thread's workspace as a picture, or the file itself.
    Pdf {
        thread: ThreadId,
        path: String,
        modified: u64,
        /// The number of the page, from 1, and its width in pixels.
        page: Option<(u32, u32)>,
    },
}

impl Content {
    /// The path of its request.
    pub fn path(&self) -> String {
        let id = |id: &str| crate::router::encode(id);
        match self {
            Self::Attachment(file) => format!("{}/{}", http::ATTACHMENTS, id(file.as_str())),
            Self::ProjectIcon(project) => format!("/api/projects/{}/icon", id(project.as_str())),
            Self::Media {
                thread,
                path,
                modified,
            } => format!(
                "/api/threads/{}/media?path={}&v={modified}",
                id(thread.as_str()),
                id(path)
            ),
            Self::Pdf {
                thread,
                path,
                modified,
                page,
            } => {
                let mut address = format!(
                    "/api/threads/{}/pdf?path={}&v={modified}",
                    id(thread.as_str()),
                    id(path)
                );
                if let Some((page, width)) = page {
                    address.push_str(&format!("&page={page}&width={width}"));
                }
                address
            }
        }
    }
}

/// Keeps a task going. Dropping it stops the task.
pub struct Running(AbortHandle);

impl Running {
    pub fn start(task: impl Future<Output = ()> + 'static) -> Self {
        let (task, handle) = abortable(task);
        leptos::task::spawn_local(async move {
            // Stopped or finished, nobody waits for it.
            let _ = task.await;
        });
        Self(handle)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_escape_their_id() {
        assert_eq!(
            Content::Attachment("a/b".into()).path(),
            "/api/attachments/a%2Fb"
        );
        assert_eq!(
            Content::ProjectIcon("../é".into()).path(),
            "/api/projects/..%2F%C3%A9/icon"
        );
        let media = Content::Media {
            thread: "t".into(),
            path: "a b/&v=é.mp4".into(),
            modified: 7,
        };
        assert_eq!(
            media.path(),
            "/api/threads/t/media?path=a%20b%2F%26v%3D%C3%A9.mp4&v=7"
        );
        let pdf = |page| Content::Pdf {
            thread: "t".into(),
            path: "é&page=9.pdf".into(),
            modified: 7,
            page,
        };
        let file = "/api/threads/t/pdf?path=%C3%A9%26page%3D9.pdf&v=7";
        assert_eq!(pdf(None).path(), file);
        assert_eq!(
            pdf(Some((2, 800))).path(),
            format!("{file}&page=2&width=800")
        );
    }
}
