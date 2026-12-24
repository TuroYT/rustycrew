//! `FilesGrep`: the text of the files of a project or thread.

use super::{Reply, git_error, search};
use crate::Shared;
use rustycrew_git::GrepSpec;
use rustycrew_proto::{GrepResult, rpc::FilesGrep};

pub async fn grep(app: &Shared, call: FilesGrep) -> Reply<GrepResult> {
    let root = search::search_root(app, &call.project_id, call.thread_id.as_ref()).await?;
    // The list is the one `@` mentions use, so a search shares its walk.
    let names = search::names_of(&root).await?;
    let spec = GrepSpec {
        query: call.query,
        case_sensitive: call.case_sensitive,
        whole_word: call.whole_word,
        regex: call.regex,
        limit: call.limit,
    };
    rustycrew_git::grep(&root, names.to_vec(), &spec)
        .await
        .map_err(git_error)
}
