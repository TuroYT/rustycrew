//! Codes that people read and type: those that make someone the owner, only in the log of the
//! server, and those that name a machine to add.

use crate::util::{digest, random_bytes};

/// Without the letters that look like digits.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// 60 bits.
const CHARS: usize = 12;

/// Three groups of four, e.g. `7K2M-9QXD-0HTR`.
pub fn new() -> String {
    random::<CHARS>()
}

/// Groups of four.
pub fn random<const N: usize>() -> String {
    let mut code = String::with_capacity(N + N / 4);
    for (index, byte) in random_bytes::<N>().into_iter().enumerate() {
        if index > 0 && index % 4 == 0 {
            code.push('-');
        }
        // 256 is a multiple of 32, so every character is as likely.
        code.push(char::from(ALPHABET[usize::from(byte % 32)]));
    }
    code
}

/// What the database keeps of a code.
pub fn hash(typed: &str) -> String {
    digest(&canonical(typed))
}

/// Forgives case, separators, and letters typed for the digits they look like.
pub fn canonical(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(CHARS + 1)
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_typed_forgivingly() {
        let code = new();
        assert_eq!(code.len(), 14);
        assert_ne!(code, new());
        assert_eq!(hash(&code), hash(&code.to_lowercase().replace('-', " ")));
        assert_eq!(hash("10AB"), hash("lo-ab"));
        assert_ne!(hash(&code), hash(&code[..13]));
        assert_ne!(hash(&code), hash(&format!("{code}0")));
        assert_ne!(hash(&code), hash(""));
        assert_ne!(hash(&code), hash("é"));
    }
}
