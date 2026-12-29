//! Reading, listing and saving files of a workspace. Nothing here leaves the workspace:
//! every path is resolved link by link and must stay under the root.

use super::paths::explain;
use crate::util::{hex, sha256_hex};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_platform::{files, path};
use rustycrew_proto::{
    DirEntry, ErrorCode, FileContent, MediaInfo, MediaKind, RpcError, media_kind,
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::UNIX_EPOCH,
};

/// Text shown or saved by the editor, in bytes. Longer files come cut.
pub const TEXT_LIMIT: usize = 2 * 1024 * 1024;
/// Images up to this size are sent whole.
pub const IMAGE_LIMIT: u64 = 10 * 1024 * 1024;
/// A file with a null byte in its first bytes is binary.
const SNIFF: usize = 8192;
const MAX_PATH_BYTES: usize = 4096;

/// Saves are one at a time, so two clients cannot both pass the version check.
static SAVING: Mutex<()> = Mutex::new(());

fn invalid(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Invalid, message)
}

/// Where a path of the workspace really is.
#[derive(Debug)]
pub struct Located {
    /// The normalized parts, relative to the root.
    parts: Vec<String>,
    /// The real location. For a path that does not exist yet: the real folder that holds
    /// its first missing part, then the missing parts.
    full: PathBuf,
    exists: bool,
}

impl Located {
    /// The real place of a path that exists, links resolved and kept inside the workspace.
    pub fn existing(&self) -> Option<&Path> {
        self.exists.then_some(self.full.as_path())
    }

    fn shown(&self) -> String {
        if self.parts.is_empty() {
            "the workspace folder".into()
        } else {
            self.parts.join("/")
        }
    }
}

/// `root` must be canonical. `path` is relative to it, or absolute inside it.
pub fn locate(root: &Path, path: &str) -> Result<Located, RpcError> {
    if path.contains('\0') {
        return Err(invalid("A path cannot contain a null character."));
    }
    if path.len() > MAX_PATH_BYTES {
        return Err(invalid("This path is too long."));
    }
    let mut parts = normalize(root, path)?;
    let mut current = root.to_owned();
    for at in 0..parts.len() {
        let next = current.join(&parts[at]);
        match fs::symlink_metadata(&next) {
            Ok(meta) if meta.is_symlink() => {
                current = follow(root, &next, &parts[..=at])?;
            }
            Ok(_) => {
                parts[at] = own_name(&next).unwrap_or_else(|| parts[at].clone());
                current.push(&parts[at]);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut full = current;
                full.extend(&parts[at..]);
                return Ok(Located {
                    parts,
                    full,
                    exists: false,
                });
            }
            Err(error) => return Err(explain(&next, &error)),
        }
        // Something that is not a folder cannot hold the rest of the path.
        if at + 1 < parts.len() && !current.is_dir() {
            return Err(invalid(format!(
                "{} is not a folder.",
                parts[..=at].join("/")
            )));
        }
    }
    Ok(Located {
        parts,
        full: current,
        exists: true,
    })
}

fn follow(root: &Path, link: &Path, parts: &[String]) -> Result<PathBuf, RpcError> {
    let target = path::canonicalize(link).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => invalid(format!(
            "{} is a link to something that does not exist.",
            parts.join("/")
        )),
        _ => explain(link, &error),
    })?;
    if target.starts_with(root) {
        Ok(target)
    } else {
        Err(invalid(format!(
            "{} is a link to something outside the workspace.",
            parts.join("/")
        )))
    }
}

/// The name on the disk, where others lead to the same file: `.GIT` and `GIT~1` for `.git`.
fn own_name(path: &Path) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let real = path::canonicalize(path).ok()?;
    Some(real.file_name()?.to_str()?.to_owned())
}

/// The parts of a path without `.` and `..`, which may not climb above the root.
fn normalize(root: &Path, path: &str) -> Result<Vec<String>, RpcError> {
    let outside = || invalid(format!("{path} is outside the workspace."));
    let given = Path::new(path);
    // On Windows `\\a` and `C:a` are neither relative nor absolute.
    let is_drive = matches!(given.components().next(), Some(Component::Prefix(_)));
    let relative = if given.has_root() || is_drive {
        let inside = path::strip_prefix(given, root).ok_or_else(outside)?;
        inside.to_str().ok_or_else(outside)?.to_owned()
    } else {
        path.to_owned()
    };
    let mut parts: Vec<String> = Vec::new();
    for part in relative.split(std::path::is_separator) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(outside());
                }
            }
            // It would lead to a device, or to a hidden part of another file.
            part if cfg!(windows) && !path::is_plain_name(part) => {
                return Err(invalid(format!("Windows has no files called {part}.")));
            }
            part => parts.push(part.to_owned()),
        }
    }
    Ok(parts)
}

/// The entries of a folder, folders first.
pub fn list(root: &Path, path: &str) -> Result<Vec<DirEntry>, RpcError> {
    let at = locate(root, path)?;
    if !at.exists {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("{} does not exist.", at.shown()),
        ));
    }
    let read = fs::read_dir(&at.full).map_err(|error| explain(&at.full, &error))?;
    let mut entries: Vec<DirEntry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| entry_of(root, &at.parts, &entry))
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

fn entry_of(root: &Path, parent: &[String], entry: &fs::DirEntry) -> Option<DirEntry> {
    let name = entry.file_name().into_string().ok()?;
    if name.eq_ignore_ascii_case(".git") {
        return None;
    }
    let is_dir = match entry.file_type().ok()? {
        kind if kind.is_symlink() => {
            // A link out of the workspace, or to nothing, is shown as a file nobody can open.
            path::canonicalize(entry.path())
                .ok()
                .filter(|target| target.starts_with(root))
                .is_some_and(|target| target.is_dir())
        }
        kind => kind.is_dir(),
    };
    let path = parent
        .iter()
        .map(String::as_str)
        .chain([name.as_str()])
        .collect::<Vec<_>>()
        .join("/");
    Some(DirEntry {
        name,
        path,
        is_dir,
        is_git: false,
    })
}

pub fn read(root: &Path, path: &str) -> Result<FileContent, RpcError> {
    let (file, size, at) = open(root, path)?;
    read_content(file, size, &at)
}

/// A picture, video or sound of the workspace, opened at its start. Stricter than the other
/// calls about the path: `..` is refused even when it stays inside.
pub fn open_media(root: &Path, path: &str) -> Result<(File, MediaInfo), RpcError> {
    if path.split(std::path::is_separator).any(|part| part == "..") {
        return Err(invalid(format!("{path} is outside the workspace.")));
    }
    let (mut file, size, at) = open(root, path)?;
    let failed = |error: io::Error| explain(&at.full, &error);
    let mut head = Vec::with_capacity(MEDIA_SNIFF);
    (&mut file)
        .take(MEDIA_SNIFF as u64)
        .read_to_end(&mut head)
        .map_err(failed)?;
    file.rewind().map_err(failed)?;
    let modified = file
        .metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis() as u64);
    let mime = media_type(&head, path).map(str::to_owned);
    Ok((
        file,
        MediaInfo {
            mime,
            size,
            modified,
        },
    ))
}

/// Enough for every signature of [`media_type`], the list of brands of an MP4 included.
const MEDIA_SNIFF: usize = 64;

/// One of [`MEDIA_TYPES`](rustycrew_proto::MEDIA_TYPES), told by the first bytes. The name
/// only decides between sound and picture where the container holds both.
fn media_type(head: &[u8], path: &str) -> Option<&'static str> {
    let sound = media_kind(path) == Some(MediaKind::Audio);
    if let Some(image) = image_type(head) {
        return Some(image);
    }
    if head.get(4..8) == Some(b"ftyp") {
        return Some(mp4_type(head, sound));
    }
    Some(match head {
        [0x1a, 0x45, 0xdf, 0xa3, ..] if head.windows(8).any(|part| part == b"matroska") => {
            "video/x-matroska"
        }
        [0x1a, 0x45, 0xdf, 0xa3, ..] if sound => "audio/webm",
        [0x1a, 0x45, 0xdf, 0xa3, ..] => "video/webm",
        _ if head.starts_with(b"OggS") && sound => "audio/ogg",
        _ if head.starts_with(b"OggS") => "video/ogg",
        _ if head.starts_with(b"fLaC") => "audio/flac",
        _ if head.starts_with(b"ID3") => "audio/mpeg",
        _ if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE") => "audio/wav",
        // A reserved word and the size of the header follow, which text does not have.
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => "image/bmp",
        // QuickTime files from before `ftyp` start with one of these boxes.
        _ if matches!(head.get(4..8), Some(b"moov" | b"mdat" | b"wide")) => "video/quicktime",
        // The frames of AAC and MP3 have no name: eleven set bits, then the layer.
        [0xff, second, ..] if second & 0xf6 == 0xf0 => "audio/aac",
        [0xff, second, ..] if second & 0xe0 == 0xe0 && second & 0x06 != 0 && *second != 0xfe => {
            "audio/mpeg"
        }
        _ => return None,
    })
}

fn mp4_type(head: &[u8], sound: bool) -> &'static str {
    let length = head
        .first_chunk()
        .map_or(0, |size| u32::from_be_bytes(*size) as usize);
    // The main brand, then after its version the ones it is compatible with.
    let brands = || {
        let listed = head.get(..length.min(head.len())).unwrap_or_default();
        head.get(8..12).into_iter().chain(
            listed
                .get(16..)
                .unwrap_or_default()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|brand| brand.as_slice()),
        )
    };
    if brands().any(|brand| brand == b"avif" || brand == b"avis") {
        "image/avif"
    } else if brands().any(|brand| matches!(brand, b"heic" | b"heix" | b"heim" | b"mif1")) {
        "image/heic"
    } else if sound || brands().take(1).any(|brand| brand == b"M4A ") {
        "audio/mp4"
    } else if brands().take(1).any(|brand| brand == b"qt  ") {
        "video/quicktime"
    } else {
        "video/mp4"
    }
}

fn open(root: &Path, path: &str) -> Result<(File, u64, Located), RpcError> {
    let at = locate(root, path)?;
    if !at.exists {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("{} does not exist.", at.shown()),
        ));
    }
    let meta = fs::metadata(&at.full).map_err(|error| explain(&at.full, &error))?;
    // A pipe or a device would never end, and a folder has no content.
    if !meta.is_file() {
        return Err(invalid(format!("{} is not a regular file.", at.shown())));
    }
    let file = File::open(&at.full).map_err(|error| explain(&at.full, &error))?;
    Ok((file, meta.len(), at))
}

fn read_content(mut file: File, size: u64, at: &Located) -> Result<FileContent, RpcError> {
    let failed = |error: io::Error| explain(&at.full, &error);
    let mut head = Vec::new();
    (&mut file)
        .take(TEXT_LIMIT as u64 + 1)
        .read_to_end(&mut head)
        .map_err(failed)?;
    if let Some(mime) = image_type(&head) {
        return read_image(file, head, size, mime).map_err(failed);
    }
    if head[..head.len().min(SNIFF)].contains(&0) {
        return Ok(FileContent::Binary { size });
    }
    let truncated = head.len() > TEXT_LIMIT;
    let mut hash = Sha256::new();
    hash.update(&head);
    if truncated {
        hash_rest(&mut file, &mut hash).map_err(failed)?;
        head.truncate(TEXT_LIMIT);
    }
    let version = hex(&hash.finalize());
    Ok(match decode(head, truncated) {
        Some(text) => FileContent::Text {
            text,
            version,
            truncated,
        },
        None => FileContent::Binary { size },
    })
}

fn hash_rest(file: &mut File, hash: &mut Sha256) -> io::Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(()),
            n => hash.update(&buffer[..n]),
        }
    }
}

fn read_image(mut file: File, mut data: Vec<u8>, size: u64, mime: &str) -> io::Result<FileContent> {
    if size > IMAGE_LIMIT {
        return Ok(FileContent::Binary { size });
    }
    (&mut file).take(IMAGE_LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > IMAGE_LIMIT {
        return Ok(FileContent::Binary {
            size: data.len() as u64,
        });
    }
    Ok(FileContent::Image {
        mime: mime.into(),
        data: STANDARD.encode(data),
    })
}

/// The text of `bytes`, or `None` when they are not UTF-8. Bytes cut in the middle of a
/// character by the size limit are dropped, they do not make a text binary.
fn decode(bytes: Vec<u8>, cut: bool) -> Option<String> {
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) => {
            let problem = error.utf8_error();
            let valid = problem.valid_up_to();
            let at_the_cut = cut && problem.error_len().is_none();
            let mut bytes = error.into_bytes();
            if !at_the_cut {
                return None;
            }
            bytes.truncate(valid);
            String::from_utf8(bytes).ok()
        }
    }
}

fn image_type(head: &[u8]) -> Option<&'static str> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if head.starts_with(PNG) {
        Some("image/png")
    } else if head.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The version of some text, as `read` reports it for a file holding exactly this.
pub fn version_of(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

/// Saves a file. `version` is what `read` returned; `None` creates a new file.
/// The old content stays whole until the new one is complete, and the mode is kept.
pub fn write(
    root: &Path,
    path: &str,
    text: &str,
    version: Option<&str>,
) -> Result<String, RpcError> {
    if text.len() > TEXT_LIMIT {
        return Err(invalid(format!(
            "This text is larger than {} MiB, which is the most that can be edited here.",
            TEXT_LIMIT / (1024 * 1024)
        )));
    }
    let at = locate(root, path)?;
    if at.parts.is_empty() {
        return Err(invalid("Choose a file to save."));
    }
    // The real place counts too: a link may lead there.
    let real = at.full.strip_prefix(root).unwrap_or(&at.full);
    let is_git = |part: &OsStr| part.eq_ignore_ascii_case(".git");
    if at.parts.iter().any(|part| is_git(part.as_ref())) || real.iter().any(is_git) {
        return Err(invalid("Files inside .git cannot be saved from here."));
    }
    let _alone = SAVING.lock().unwrap_or_else(PoisonError::into_inner);
    let old = check_version(&at, version)?;
    replace(&at.full, text.as_bytes(), old.as_ref()).map_err(|error| explain(&at.full, &error))?;
    Ok(version_of(text.as_bytes()))
}

/// The metadata of the file about to be replaced, `None` for a new file.
fn check_version(at: &Located, version: Option<&str>) -> Result<Option<fs::Metadata>, RpcError> {
    let changed = |why: &str| {
        RpcError::new(
            ErrorCode::Conflict,
            format!("{} {why}. Reload it before saving.", at.shown()),
        )
    };
    let meta = at
        .exists
        .then(|| fs::metadata(&at.full))
        .transpose()
        .map_err(|error| explain(&at.full, &error))?;
    match (meta, version) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(changed("was deleted or renamed")),
        (Some(_), None) => Err(changed("already exists")),
        (Some(meta), Some(version)) => {
            if !meta.is_file() {
                return Err(invalid(format!("{} is not a regular file.", at.shown())));
            }
            if meta.permissions().readonly() {
                return Err(invalid(format!("{} is read-only.", at.shown())));
            }
            let current = current_version(&at.full, meta.len())?;
            if current == version {
                Ok(Some(meta))
            } else {
                Err(changed("changed on disk"))
            }
        }
    }
}

/// What `read` would report, without keeping the content. Too large to edit is a conflict.
fn current_version(path: &Path, size: u64) -> Result<String, RpcError> {
    if size > TEXT_LIMIT as u64 {
        return Err(RpcError::new(
            ErrorCode::Conflict,
            "This file is larger than the editor can handle, so it cannot be replaced from here.",
        ));
    }
    let bytes = fs::read(path).map_err(|error| explain(path, &error))?;
    Ok(version_of(&bytes))
}

fn replace(target: &Path, bytes: &[u8], old: Option<&fs::Metadata>) -> io::Result<()> {
    let folder = target
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(
        ".rustycrew-{}.tmp",
        &crate::util::random_token()[..12]
    ));
    let written =
        write_temporary(&temporary, bytes, old).and_then(|()| files::replace(&temporary, target));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
        return written;
    }
    // Makes the rename durable. Not every file system lets a folder be synced.
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
    Ok(())
}

fn write_temporary(path: &Path, bytes: &[u8], old: Option<&fs::Metadata>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Some(old) = old {
        file.set_permissions(old.permissions())?;
    }
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests;
