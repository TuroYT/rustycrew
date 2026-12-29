//! Pictures, videos and sounds of a workspace that the panel can show.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

/// Every type a media file is served under. SVG is not one: it can hold script, and is shown as
/// text or from a `data:` address.
pub const MEDIA_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/avif",
    "image/heic",
    "video/mp4",
    "video/quicktime",
    "video/webm",
    "video/x-matroska",
    "video/ogg",
    "audio/mpeg",
    "audio/mp4",
    "audio/aac",
    "audio/wav",
    "audio/ogg",
    "audio/webm",
    "audio/flac",
];

/// What a file of this name is expected to be. Its content has the last word, see
/// [`MediaInfo::mime`].
pub fn media_kind(path: &str) -> Option<MediaKind> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif" | "heic" | "heif" => {
            MediaKind::Image
        }
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "ogv" => MediaKind::Video,
        "mp3" | "m4a" | "aac" | "wav" | "ogg" | "oga" | "opus" | "flac" | "weba" => {
            MediaKind::Audio
        }
        _ => return None,
    })
}

/// The answer of `FileMedia`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    /// One of [`MEDIA_TYPES`], told by the first bytes. `None` when they are none of them.
    pub mime: Option<String>,
    pub size: u64,
    /// When the content last changed, in milliseconds since 1970. Tells the page to load it
    /// again.
    pub modified: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_go_by_extension() {
        assert_eq!(media_kind("a/9x16.MP4"), Some(MediaKind::Video));
        assert_eq!(media_kind("x.jpeg"), Some(MediaKind::Image));
        assert_eq!(media_kind("x.opus"), Some(MediaKind::Audio));
        for other in [
            "",
            "mp4",
            "a.svg",
            "a.html",
            "a.ts",
            "mp4/readme",
            "a.mp4/b",
        ] {
            assert_eq!(media_kind(other), None, "{other}");
        }
    }
}
