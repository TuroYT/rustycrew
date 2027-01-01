//! Secrets that the user hands to an agent, each in a file that only the user can read.
//!
//! The conversation, the database and the log never hold them: the agent gets a path. A file is
//! deleted after a day, and with its thread.

use crate::{
    Config,
    api::{Reply, invalid},
    util::{internal, random_token},
};
use rustycrew_platform::private;
use rustycrew_proto::{ErrorCode, MAX_SECRET_BYTES, RpcError, SecretText, ThreadId};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub const LIFE: Duration = Duration::from_secs(24 * 60 * 60);
/// Where those of a thread that has not started are.
const UNSENT: &str = "unsent";

/// Writes the secret exactly as it was given, and returns the path of the file.
pub async fn keep(config: &Config, thread: Option<&ThreadId>, value: SecretText) -> Reply<PathBuf> {
    let text = value.reveal();
    if text.trim().is_empty() {
        return Err(invalid("Type the secret first."));
    }
    if text.len() > MAX_SECRET_BYTES {
        return Err(invalid(format!(
            "This secret is too long: at most {} KB. Put it in a file yourself and tell the agent where it is.",
            MAX_SECRET_BYTES / 1024
        )));
    }
    let folder = config
        .secrets()
        .join(thread.map_or(UNSENT, ThreadId::as_str));
    let written = tokio::task::spawn_blocking(move || write(&folder, value.reveal())).await;
    written.map_err(internal)?.map_err(|error| {
        tracing::warn!("cannot save a secret: {error}");
        RpcError::new(
            ErrorCode::External,
            format!("The secret could not be saved on the server's machine: {error}"),
        )
    })
}

fn write(folder: &Path, text: &str) -> io::Result<PathBuf> {
    private::create_dir(folder)?;
    let path = folder.join(random_token());
    let written = private::create_new(&path).and_then(|mut file| file.write_all(text.as_bytes()));
    if let Err(error) = written {
        // Half a secret is of no use to anybody.
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

/// Deletes those of a thread that is gone.
pub async fn forget(config: &Config, thread: &ThreadId) {
    let folder = config.secrets().join(thread.as_str());
    let gone = tokio::fs::remove_dir_all(&folder).await;
    if let Err(error) = gone
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%thread, "cannot delete the secrets of a thread: {error}");
    }
}

/// Deletes those that are a day old.
pub async fn prune(config: &Config, now: SystemTime) {
    let root = config.secrets();
    let pruned = tokio::task::spawn_blocking(move || prune_in(&root, now)).await;
    if let Ok(Err(error)) = pruned
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!("cannot delete old secrets: {error}");
    }
}

fn prune_in(root: &Path, now: SystemTime) -> io::Result<()> {
    let is_old = |entry: &fs::DirEntry| {
        let changed = entry.metadata().and_then(|meta| meta.modified());
        // A date in the future, after the clock was set back, is not old.
        changed.is_ok_and(|changed| now.duration_since(changed).is_ok_and(|age| age >= LIFE))
    };
    // One that cannot be deleted must not keep the others.
    let mut failed = None;
    for folder in fs::read_dir(root)?.flatten() {
        // Looked at first: deleting a file in it makes it new again. An empty folder goes a day
        // later, so that none goes while a secret is being written in it.
        let folder_is_old = is_old(&folder);
        for file in fs::read_dir(folder.path()).into_iter().flatten().flatten() {
            if is_old(&file)
                && let Err(error) = fs::remove_file(file.path())
            {
                failed = Some(error);
            }
        }
        if folder_is_old {
            // Fails when something is left in it.
            let _ = fs::remove_dir(folder.path());
        }
    }
    failed.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(home: &Path) -> Config {
        Config::new(home.to_owned(), "127.0.0.1:0".parse().unwrap())
    }

    #[tokio::test]
    async fn a_secret_is_written_as_it_is_for_its_owner_only() {
        let home = tempfile::tempdir().unwrap();
        let config = config(home.path());
        let text = "-----BEGIN KEY-----\n\u{e9} \n-----END KEY-----\n";
        let thread = ThreadId::from("thr");
        let path = keep(&config, Some(&thread), SecretText::new(text)).await;
        let path = path.unwrap();
        assert!(path.starts_with(config.secrets().join("thr")));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
            assert_eq!(mode(&config.secrets()), 0o700);
        }
        let other = keep(&config, None, SecretText::new("x")).await.unwrap();
        assert!(other.starts_with(config.secrets().join(UNSENT)));

        forget(&config, &thread).await;
        assert!(!path.exists() && other.exists());
        // Nothing to delete is fine.
        forget(&config, &thread).await;
    }

    #[tokio::test]
    async fn nothing_and_too_much_are_refused() {
        let home = tempfile::tempdir().unwrap();
        let config = config(home.path());
        for text in ["", " \n\t"] {
            let refused = keep(&config, None, SecretText::new(text)).await;
            assert_eq!(refused.unwrap_err().code, ErrorCode::Invalid);
        }
        let most = "a".repeat(MAX_SECRET_BYTES);
        let over = format!("{most}a");
        assert!(keep(&config, None, SecretText::new(most)).await.is_ok());
        let refused = keep(&config, None, SecretText::new(over)).await;
        assert!(refused.unwrap_err().message.contains("at most 64 KB"));
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_made_is_an_error_without_the_secret() {
        let home = tempfile::tempdir().unwrap();
        let config = config(home.path());
        fs::write(config.secrets(), "in the way").unwrap();
        let refused = keep(&config, None, SecretText::new("hunter2")).await;
        let error = refused.unwrap_err();
        assert_eq!(error.code, ErrorCode::External);
        assert!(!error.message.contains("hunter2"));
    }

    #[test]
    fn secrets_go_after_a_day() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("secrets");
        assert!(prune_in(&root, SystemTime::now()).is_err(), "no folder yet");
        let path = write(&root.join("thr"), "x").unwrap();
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        let second = Duration::from_secs(1);

        prune_in(&root, written - second).unwrap();
        prune_in(&root, written + LIFE - second).unwrap();
        assert!(path.exists());
        prune_in(&root, written + LIFE).unwrap();
        assert!(!path.exists());
        // The folder follows a day after its last file.
        prune_in(&root, SystemTime::now() + LIFE + second).unwrap();
        assert!(!root.join("thr").exists() && root.exists());
    }
}
