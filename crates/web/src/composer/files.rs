//! Files on their way to a message: what is known about them, and what is refused.

use rustycrew_i18n::t;
use rustycrew_proto::{Attachment, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS};

#[derive(Clone, Debug, PartialEq)]
pub enum FileState {
    /// Bytes sent so far.
    Uploading {
        sent: u64,
    },
    Done(Attachment),
    /// The words to show next to the retry button.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileEntry {
    /// Local number, stable while the page lives.
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub mime: String,
    /// A `blob:` address of the local file, for the thumbnail while it uploads.
    pub preview: Option<String>,
    pub state: FileState,
}

/// The types the server shows as images, and agents that read images accept.
pub fn is_image(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

impl FileEntry {
    pub fn is_image(&self) -> bool {
        is_image(&self.mime)
    }

    pub fn attachment(&self) -> Option<&Attachment> {
        match &self.state {
            FileState::Done(attachment) => Some(attachment),
            _ => None,
        }
    }
}

/// Why a file was not taken. `Display` is written to be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Rejection {
    TooMany,
    TooLarge { name: String, size: u64 },
    Empty { name: String },
    Images { name: String, agent: String },
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let limit = format_size(MAX_ATTACHMENT_BYTES as u64);
        let words = match self {
            Self::TooMany => t!(
                format!(
                    "A message holds up to {MAX_ATTACHMENTS} files. Send this one first, then attach the rest."
                ),
                format!(
                    "Un message contient au plus {MAX_ATTACHMENTS} fichiers. Envoyez celui-ci, puis joignez le reste."
                )
            ),
            Self::TooLarge { name, size } => t!(
                format!(
                    "{name} is {}. Files can be up to {limit}.",
                    format_size(*size)
                ),
                format!(
                    "{name} fait {}. Les fichiers sont limités à {limit}.",
                    format_size(*size)
                )
            ),
            Self::Empty { name } => t!(
                format!("{name} is empty, or it is a folder. Attach files, not folders."),
                format!(
                    "{name} est vide, ou c’est un dossier. Joignez des fichiers, pas des dossiers."
                )
            ),
            Self::Images { name, agent } => t!(
                format!(
                    "{agent} does not read images, so {name} was not attached. Pick another agent to send it."
                ),
                format!(
                    "{agent} ne lit pas les images : {name} n’a pas été joint. Choisissez un autre agent pour l’envoyer."
                )
            ),
        };
        f.write_str(&words)
    }
}

/// Checks one file before it is uploaded. `taken` counts the files already in the message.
pub fn check(
    name: &str,
    size: f64,
    mime: &str,
    taken: usize,
    images_ok: bool,
    agent: &str,
) -> Result<(), Rejection> {
    let name = name.to_owned();
    if taken >= MAX_ATTACHMENTS {
        return Err(Rejection::TooMany);
    }
    if size <= 0.0 || size.is_nan() {
        return Err(Rejection::Empty { name });
    }
    if size > MAX_ATTACHMENT_BYTES as f64 {
        return Err(Rejection::TooLarge {
            name,
            size: size as u64,
        });
    }
    if is_image(mime) && !images_ok {
        return Err(Rejection::Images {
            name,
            agent: agent.to_owned(),
        });
    }
    Ok(())
}

/// How far the uploads of a message are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub uploading: usize,
    pub failed: usize,
    /// 0 to 100, over every file still uploading.
    pub percent: u8,
}

pub fn progress(files: &[FileEntry]) -> Progress {
    let (mut sent, mut total) = (0u64, 0u64);
    let mut out = Progress::default();
    for file in files {
        match &file.state {
            FileState::Uploading { sent: done } => {
                out.uploading += 1;
                sent += (*done).min(file.size);
                total += file.size;
            }
            FileState::Failed(_) => out.failed += 1,
            FileState::Done(_) => {}
        }
    }
    if let Some(percent) = (sent * 100).checked_div(total) {
        out.percent = u8::try_from(percent).unwrap_or(100);
    }
    out
}

/// `812 B`, `12 KB`, `1.4 MB`. One decimal under 10, none above.
pub fn format_size(bytes: u64) -> String {
    let units: [&str; 4] = t!(["B", "KB", "MB", "GB"], ["o", "Ko", "Mo", "Go"]);
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 9.95 {
        format!("{value:.0} {}", units[unit])
    } else {
        let figure = format!("{value:.1}");
        format!(
            "{} {}",
            t!(figure.clone(), figure.replace('.', ",")),
            units[unit]
        )
    }
}

/// A name cut in the middle to fit `max` characters, so that the extension stays.
pub fn short_name(name: &str, max: usize) -> String {
    let count = name.chars().count();
    if count <= max || max < 3 {
        return name.to_owned();
    }
    let tail = (max - 1) / 2;
    let head = max - 1 - tail;
    let start: String = name.chars().take(head).collect();
    let end: String = name.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(state: FileState, size: u64) -> FileEntry {
        FileEntry {
            id: 1,
            name: "a".into(),
            size,
            mime: "text/plain".into(),
            preview: None,
            state,
        }
    }

    fn limit() -> f64 {
        MAX_ATTACHMENT_BYTES as f64
    }

    #[test]
    fn size_limits_are_exact() {
        let ok = |size: f64| check("f", size, "text/plain", 0, true, "A");
        assert_eq!(ok(1.0), Ok(()));
        assert_eq!(ok(limit()), Ok(()));
        assert!(matches!(ok(limit() + 1.0), Err(Rejection::TooLarge { .. })));
        assert!(matches!(ok(0.0), Err(Rejection::Empty { .. })));
        assert!(matches!(ok(f64::NAN), Err(Rejection::Empty { .. })));
    }

    #[test]
    fn the_count_limit_is_exact() {
        let at = |taken| check("f", 1.0, "text/plain", taken, true, "A");
        assert_eq!(at(MAX_ATTACHMENTS - 1), Ok(()));
        assert_eq!(at(MAX_ATTACHMENTS), Err(Rejection::TooMany));
    }

    #[test]
    fn images_need_an_agent_that_reads_them() {
        assert_eq!(check("a.png", 1.0, "image/png", 0, true, "A"), Ok(()));
        let refused = check("a.png", 1.0, "image/png", 0, false, "Codex").unwrap_err();
        assert_eq!(
            refused.to_string(),
            "Codex does not read images, so a.png was not attached. Pick another agent to send it."
        );
        // Other files are fine either way, and so is an unknown type.
        assert_eq!(check("a.txt", 1.0, "text/plain", 0, false, "A"), Ok(()));
        assert_eq!(check("a", 1.0, "", 0, false, "A"), Ok(()));
    }

    #[test]
    fn refusals_explain_the_limit() {
        let large = Rejection::TooLarge {
            name: "big.zip".into(),
            size: 25 * 1024 * 1024,
        };
        assert_eq!(
            large.to_string(),
            "big.zip is 25 MB. Files can be up to 20 MB."
        );
        assert!(Rejection::TooMany.to_string().contains("20 files"));
    }

    #[test]
    fn sizes_read_naturally_on_every_boundary() {
        for (bytes, shown) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (1536, "1.5 KB"),
            (10 * 1024 - 1, "10 KB"),
            (10 * 1024, "10 KB"),
            (1024 * 1024, "1.0 MB"),
            (20 * 1024 * 1024, "20 MB"),
            (u64::MAX, "17179869184 GB"),
        ] {
            assert_eq!(format_size(bytes), shown);
        }
    }

    #[test]
    fn names_are_cut_in_the_middle_between_characters() {
        assert_eq!(short_name("main.rs", 7), "main.rs");
        assert_eq!(short_name("main.rs", 6), "mai…rs");
        assert_eq!(short_name("capture d'écran 🦀.png", 9), "capt….png");
        assert_eq!(short_name("abcdef", 2), "abcdef");
        assert_eq!(short_name("", 5), "");
        for max in 3..12 {
            let cut = short_name("é🦀ééééééééé🦀", max);
            assert_eq!(cut.chars().count(), max, "{cut}");
        }
    }

    #[test]
    fn progress_adds_up_over_files_still_uploading() {
        assert_eq!(progress(&[]), Progress::default());
        let files = [
            entry(FileState::Uploading { sent: 50 }, 100),
            entry(FileState::Uploading { sent: 0 }, 300),
            entry(FileState::Failed("x".into()), 10),
            entry(
                FileState::Done(Attachment {
                    id: "a".into(),
                    name: "a".into(),
                    mime: "text/plain".into(),
                    size: 1,
                }),
                1,
            ),
        ];
        assert_eq!(
            progress(&files),
            Progress {
                uploading: 2,
                failed: 1,
                percent: 12
            }
        );
    }

    #[test]
    fn progress_never_goes_past_a_hundred() {
        let over = [entry(FileState::Uploading { sent: 500 }, 100)];
        assert_eq!(progress(&over).percent, 100);
        let unknown = [entry(FileState::Uploading { sent: 0 }, 0)];
        assert_eq!(progress(&unknown).percent, 0);
    }
}
