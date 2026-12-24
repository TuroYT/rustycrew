//! Cuts what a program prints on stderr into the lines that are reported while it runs.

use crate::text;

/// Longest unfinished line kept while waiting for its end.
pub(crate) const PENDING_LINE: usize = 4096;

/// Git ends progress lines with a carriage return and keeps the final one, so both `\r` and
/// `\n` end a line. Every line handed out has had its credentials removed.
#[derive(Default)]
pub(crate) struct Lines {
    pending: Vec<u8>,
    /// Bytes of the line being read were dropped for lack of room.
    cut: bool,
}

impl Lines {
    /// Calls `each` with every non-blank line the chunk completes.
    pub fn push(&mut self, chunk: &[u8], each: &mut dyn FnMut(&str)) {
        for part in chunk.split_inclusive(|byte| matches!(byte, b'\r' | b'\n')) {
            let ends = part
                .last()
                .is_some_and(|byte| matches!(byte, b'\r' | b'\n'));
            let body = &part[..part.len() - usize::from(ends)];
            let room = PENDING_LINE - self.pending.len();
            self.cut |= body.len() > room;
            self.pending
                .extend_from_slice(&body[..body.len().min(room)]);
            if ends {
                self.finish(each);
            }
        }
    }

    /// The line that was still going when the program closed its output.
    pub fn finish(&mut self, each: &mut dyn FnMut(&str)) {
        let text = String::from_utf8_lossy(&self.pending);
        let mut line = text.trim();
        if self.cut {
            // A cut may fall inside an address and take its `@host` along: the password
            // would no longer look like one. The last word is not trusted.
            line = line
                .rfind(char::is_whitespace)
                .map_or("", |end| &line[..end]);
        }
        let line = text::redact(line);
        let line = line.trim();
        if !line.is_empty() {
            each(line);
        }
        self.pending.clear();
        self.cut = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(chunks: &[&[u8]]) -> Vec<String> {
        let mut lines = Lines::default();
        let mut seen = Vec::new();
        let mut each = |line: &str| seen.push(line.to_owned());
        for chunk in chunks {
            lines.push(chunk, &mut each);
        }
        lines.finish(&mut each);
        seen
    }

    #[test]
    fn carriage_returns_and_line_feeds_both_end_a_line() {
        assert_eq!(
            collect(&[b"Receiving 1%\rReceiving 2%\r\ndone\n"]),
            ["Receiving 1%", "Receiving 2%", "done"]
        );
        assert_eq!(collect(&[b"unfinished"]), ["unfinished"]);
        assert!(collect(&[b""]).is_empty());
        assert!(collect(&[b"\r\n \n\r"]).is_empty());
    }

    #[test]
    fn a_line_arriving_in_pieces_is_one_line() {
        assert_eq!(collect(&[b"Writ", b"ing 40", b"%\r"]), ["Writing 40%"]);
    }

    #[test]
    fn every_line_loses_the_credentials_of_its_addresses() {
        let seen = collect(&[
            b"fatal: unable to access 'https://user:secret@host.test/r.git/'\r",
            b"Cloning into https://tok@host.test/x\n",
        ]);
        assert_eq!(
            seen,
            [
                "fatal: unable to access 'https://host.test/r.git/'",
                "Cloning into https://host.test/x"
            ]
        );
    }

    #[test]
    fn an_address_split_between_two_reads_is_still_cleaned() {
        let line = b"remote: https://user:secret@host.test/r.git\n";
        for at in 0..line.len() {
            let seen = collect(&[&line[..at], &line[at..]]);
            assert_eq!(seen, ["remote: https://host.test/r.git"], "split at {at}");
        }
    }

    #[test]
    fn a_cut_never_leaves_a_password_without_its_host() {
        // The padding moves the address across the limit one byte at a time, so that the cut
        // falls in the scheme, the user, the password and the host in turn.
        let url = "https://user:secret@host.test/r.git";
        for word in ["a", "é"] {
            for count in (PENDING_LINE - url.len() - 8) / word.len()..=PENDING_LINE / word.len() {
                for gap in [" ", "\t'"] {
                    let line = format!("{}{gap}{url}\n", word.repeat(count));
                    for seen in collect(&[line.as_bytes()]) {
                        assert!(!seen.contains("secret"), "{count}: {seen}");
                        assert!(!seen.contains("user"), "{count}: {seen}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_line_at_the_limit_is_kept_and_one_byte_over_is_cut() {
        let at_limit = format!("{} end", "a".repeat(PENDING_LINE - 4));
        assert_eq!(at_limit.len(), PENDING_LINE);
        assert_eq!(collect(&[at_limit.as_bytes(), b"\n"]), [at_limit.as_str()]);
        let over = format!("{at_limit}x\n");
        // The last word is dropped with the byte that did not fit.
        assert_eq!(collect(&[over.as_bytes()]), ["a".repeat(PENDING_LINE - 4)]);
        // The next line starts clean.
        assert_eq!(
            collect(&[over.as_bytes(), b"next\n"]),
            ["a".repeat(PENDING_LINE - 4), "next".to_owned()]
        );
    }

    #[test]
    fn a_cut_in_the_middle_of_a_character_is_not_an_error() {
        let line = format!("ab {}\n", "é".repeat(PENDING_LINE));
        assert_eq!(collect(&[line.as_bytes()]), ["ab"]);
    }
}
