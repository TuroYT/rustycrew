//! The key of OpenRouter, in a file of its own that only the owner can read.

use crate::config::{openrouter_key, write_private};
use rustycrew_platform::private;
use std::{fmt, fs, io, path::Path};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 512;

#[derive(Clone)]
pub(super) struct Key(Zeroizing<String>);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(hidden)")
    }
}

impl Key {
    /// `None` for what cannot be a key, such as two words or a page pasted by mistake.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let fits = !text.is_empty() && text.len() <= MAX_BYTES;
        (fits && text.bytes().all(|byte| byte.is_ascii_graphic()))
            .then(|| Self(Zeroizing::new(text.to_owned())))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Dictation is off without it, and everything else goes on.
    pub fn read(home: &Path) -> Option<Self> {
        let path = openrouter_key(home);
        let text = match fs::read_to_string(&path) {
            Ok(text) => Zeroizing::new(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) => {
                tracing::error!("cannot read {}: {error}", path.display());
                return None;
            }
        };
        if let Err(error) = private::restrict_if_exists(&path) {
            tracing::error!("cannot restrict {}: {error}", path.display());
        }
        let key = Self::parse(&text);
        if key.is_none() {
            tracing::error!("{} does not hold a key", path.display());
        }
        key
    }

    pub fn write(&self, home: &Path) -> io::Result<()> {
        write_private(&openrouter_key(home), self.expose().as_bytes())
    }

    pub fn forget(home: &Path) -> io::Result<()> {
        match fs::remove_file(openrouter_key(home)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::testing::assert_private;

    #[test]
    fn only_one_word_of_plain_letters_is_a_key() {
        assert_eq!(Key::parse(" a-key_1\n").unwrap().expose(), "a-key_1");
        assert!(Key::parse(&"k".repeat(MAX_BYTES)).is_some());
        for bad in [
            "",
            "  ",
            "two words",
            "a\nb",
            "clé",
            &"k".repeat(MAX_BYTES + 1),
        ] {
            assert!(Key::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_file_is_private_and_the_key_is_never_printed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Key::read(dir.path()).is_none());
        Key::forget(dir.path()).unwrap();
        let key = Key::parse("s3cret").unwrap();
        assert!(!format!("{key:?}").contains("s3cret"));
        key.write(dir.path()).unwrap();
        assert_private(&openrouter_key(dir.path()));
        assert_eq!(Key::read(dir.path()).unwrap().expose(), "s3cret");
        fs::write(openrouter_key(dir.path()), "not a key").unwrap();
        assert!(Key::read(dir.path()).is_none());
        Key::forget(dir.path()).unwrap();
        assert!(!openrouter_key(dir.path()).exists());
    }
}
