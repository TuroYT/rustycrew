//! Files dropped on the window.
//!
//! WebKitGTK tells a page that something is dragged over it, but never gives it the files.
//! So we read them, and repeat the drag to the page the way every other browser does it.

use base64::{Engine, engine::general_purpose::STANDARD};
use gtk::gio;
use rustycrew_i18n::t;
use rustycrew_proto::{MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS};
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use wry::DragDropEvent;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drag {
    Over,
    Left,
    Dropped(Vec<PathBuf>),
}

/// `None` for what is not a file, like a link, and for the steps in between.
pub fn follow(event: DragDropEvent) -> Option<Drag> {
    let files = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        let mut paths = paths;
        paths.retain(|path| path.is_absolute() && path.exists());
        paths
    };
    match event {
        DragDropEvent::Enter { paths, .. } => (!files(paths).is_empty()).then_some(Drag::Over),
        DragDropEvent::Drop { paths, .. } => Some(Drag::Dropped(files(paths))),
        DragDropEvent::Leave => Some(Drag::Left),
        _ => None,
    }
}

/// A file as `page.js` takes it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Dropped {
    name: String,
    kind: String,
    size: u64,
    /// In base 64. Missing when the page will refuse the file for its size.
    data: Option<String>,
}

/// Reads the files, one more than a message holds so that the page says it. Blocks.
pub fn read(paths: &[PathBuf]) -> Vec<io::Result<Dropped>> {
    paths
        .iter()
        .take(MAX_ATTACHMENTS + 1)
        .map(|path| read_one(path))
        .collect()
}

fn read_one(path: &Path) -> io::Result<Dropped> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let about = |error: io::Error| io::Error::new(error.kind(), format!("{name}: {error}"));
    let details = fs::metadata(path).map_err(about)?;
    if !details.is_file() {
        return Err(io::Error::other(t!(
            format!("{name} is not a file."),
            format!("{name} n’est pas un fichier.")
        )));
    }
    let small = usize::try_from(details.len()).is_ok_and(|size| size <= MAX_ATTACHMENT_BYTES);
    let data = small
        .then(|| fs::read(path).map(|bytes| STANDARD.encode(bytes)))
        .transpose()
        .map_err(about)?;
    let (content, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    Ok(Dropped {
        kind: gio::content_type_get_mime_type(&content).map_or(String::new(), Into::into),
        size: details.len(),
        name,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_read_and_the_rest_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        fs::write(path("é.png"), "x").unwrap();
        fs::write(path("empty"), "").unwrap();
        for (name, size) in [
            ("fits", MAX_ATTACHMENT_BYTES),
            ("huge", MAX_ATTACHMENT_BYTES + 1),
        ] {
            let file = fs::File::create(path(name)).unwrap();
            file.set_len(size as u64).unwrap();
        }
        let image = read_one(&path("é.png")).unwrap();
        assert_eq!((image.name.as_str(), image.size), ("é.png", 1));
        assert_eq!(image.kind, "image/png");
        assert_eq!(image.data.as_deref(), Some("eA=="));
        assert_eq!(read_one(&path("empty")).unwrap().data.as_deref(), Some(""));
        assert!(read_one(&path("fits")).unwrap().data.is_some());
        assert!(read_one(&path("huge")).unwrap().data.is_none());
        assert!(read_one(folder.path()).is_err());
        let gone = read_one(&path("gone")).unwrap_err().to_string();
        assert!(gone.starts_with("gone: "), "{gone}");
        assert_eq!(read(&vec![path("empty"); 50]).len(), MAX_ATTACHMENTS + 1);
    }

    #[test]
    fn links_are_no_files() {
        let enter = |path: &str| {
            follow(DragDropEvent::Enter {
                paths: vec![path.into()],
                position: (0, 0),
            })
        };
        assert_eq!(enter("https://example.com/a"), None);
        assert_eq!(enter("/does/not/exist"), None);
        assert_eq!(enter("/"), Some(Drag::Over));
    }
}
