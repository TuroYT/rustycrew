//! `FilesList`, `FileRead` and `FileWrite`: the file calls of a thread's workspace.

use super::{Reply, files, workspace};
use crate::{Shared, util::internal};
use rustycrew_proto::{rpc::*, *};

pub async fn list(app: &Shared, call: FilesList) -> Reply<Vec<DirEntry>> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let (root, path) = (located.root, call.path);
    blocking(move || files::list(&root, &path)).await
}

pub async fn read(app: &Shared, call: FileRead) -> Reply<FileContent> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let (root, path) = (located.root, call.path);
    blocking(move || files::read(&root, &path)).await
}

pub async fn media(app: &Shared, call: FileMedia) -> Reply<MediaInfo> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let (root, path) = (located.root, call.path);
    blocking(move || files::open_media(&root, &path).map(|(_, info)| info)).await
}

pub async fn pdf(app: &Shared, call: PdfInfo) -> Reply<PdfPages> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let (root, path) = (located.root, call.path);
    let done = crate::pdf::run(root, path, crate::pdf::Job::Info).await?;
    let pages = done
        .output
        .try_into()
        .map_err(|_| internal("no page count"))?;
    Ok(PdfPages {
        pages: u32::from_be_bytes(pages),
        size: done.size,
        modified: done.modified,
    })
}

pub async fn write(app: &Shared, call: FileWrite) -> Reply<String> {
    let located = workspace::locate(app, &call.thread_id).await?;
    // Until its worktree exists the folder is the project's own, not this thread's.
    located.refuse_if_pending()?;
    let (
        root,
        FileWrite {
            path,
            text,
            version,
            ..
        },
    ) = (located.root, call);
    blocking(move || files::write(&root, &path, &text, version.as_deref())).await
}

/// File system calls block, and saving takes a lock: keep them off the async threads.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Reply<T> + Send + 'static) -> Reply<T> {
    tokio::task::spawn_blocking(work).await.map_err(internal)?
}
