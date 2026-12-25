//! What Windows and a terminal say to each other before the shell can write.
//!
//! `portable-pty` asks Windows to begin where the cursor of the terminal stands. Windows
//! then asks for that place and shows nothing until it knows. No terminal may be attached
//! yet, and one attached later would answer again, to the shell: so the answer is given here
//! and the question is not passed on.

pub(crate) const QUESTION: &[u8] = b"\x1b[6n";
/// The first line and column.
pub(crate) const ANSWER: &[u8] = b"\x1b[1;1R";

/// Takes the first question out of the output, wherever the reads cut it.
#[derive(Default)]
pub(crate) struct Handshake {
    /// The start of a question whose end has not come yet.
    held: Vec<u8>,
    done: bool,
}

impl Handshake {
    pub(crate) fn without_question(&mut self, read: &[u8]) -> Vec<u8> {
        let mut output = std::mem::take(&mut self.held);
        output.extend_from_slice(read);
        if self.done {
            return output;
        }
        let found = output
            .windows(QUESTION.len())
            .position(|part| part == QUESTION);
        if let Some(at) = found {
            self.done = true;
            output.drain(at..at + QUESTION.len());
            return output;
        }
        let held = (1..QUESTION.len())
            .rev()
            .find(|length| output.ends_with(&QUESTION[..*length]))
            .unwrap_or(0);
        self.held = output.split_off(output.len() - held);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(reads: &[&[u8]]) -> String {
        let mut handshake = Handshake::default();
        let passed: Vec<u8> = reads
            .iter()
            .flat_map(|read| handshake.without_question(read))
            .collect();
        String::from_utf8(passed).unwrap()
    }

    #[test]
    fn only_the_first_question_is_taken_out() {
        assert_eq!(passed(&[b"\x1b[6nPS>"]), "PS>");
        assert_eq!(passed(&[b"a\x1b[6nb\x1b[6nc"]), "ab\x1b[6nc");
        assert_eq!(passed(&[b"", b"a"]), "a");
        assert_eq!(
            passed(&[b"\x1b[6m\x1b[6"]),
            "\x1b[6m",
            "its end may still come"
        );
    }

    #[test]
    fn a_question_cut_anywhere_is_found() {
        for cut in 0..=QUESTION.len() {
            let (start, end) = QUESTION.split_at(cut);
            assert_eq!(passed(&[b"a", start, end, b"b"]), "ab", "{cut}");
        }
        let each: Vec<&[u8]> = QUESTION.chunks(1).collect();
        assert_eq!(passed(&each), "");
        assert_eq!(passed(&[b"\x1b[", b"0m"]), "\x1b[0m");
    }
}
