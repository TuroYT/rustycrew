//! Whether a shell command only reads.
//!
//! A small part of the shell is understood: words, quotes, pipes and lists. Anything that could
//! mean more (variables, substitutions, files written to, a program or an option that is not
//! listed) makes the answer no. Bash and zsh read what is accepted here alike.

use super::git;

const MAX_COMMAND: usize = 8 * 1024;

/// Programs that take their words as they are.
const SPEAKERS: [&str; 4] = ["pwd", "echo", "true", "false"];
/// Programs whose options only change what they print.
const READERS: [&str; 18] = [
    "ls", "cat", "head", "tail", "wc", "cut", "tr", "nl", "stat", "du", "df", "cmp", "diff",
    "which", "basename", "dirname", "realpath", "readlink",
];
/// Long options of the readers. An alias can put another program behind a usual name, such as
/// `bat` for `cat`, whose `--pager` runs a command.
const READER_LONG: &str = "help version color colour all almost-all human-readable lines bytes \
    chars words max-depth summarize brief recursive unified quiet silent delimiter fields \
    characters complement output-delimiter format terse number side-by-side ignore-all-space \
    ignore-space-change ignore-case exclude sort time group-directories-first directory \
    relative-to canonicalize zero total apparent-size reverse size inode show-all show-ends \
    show-tabs squeeze-blank only-delimited delete squeeze-repeats";

/// The shell of Claude Code can have `ugrep` behind `grep`, which runs commands with `--filter`
/// and writes a file with `--save-config`.
const GREP: Options = Options {
    flags: "niIlLcwxEFGPvhHoqsrRab0123456789",
    valued: "efmABC",
    long: "include exclude exclude-dir line-number ignore-case files-with-matches \
           files-without-match count word-regexp line-regexp extended-regexp fixed-strings \
           perl-regexp basic-regexp invert-match only-matching no-filename with-filename \
           recursive dereference-recursive color colour context after-context before-context \
           max-count regexp quiet silent no-messages text byte-offset null",
};
/// Some versions of it change files in place.
const JQ: Options = Options {
    flags: "rcnsSjeaRMC",
    valued: "",
    long: "arg argjson args jsonargs slurpfile rawfile raw-output raw-input compact-output \
           null-input join-output ascii-output exit-status slurp sort-keys tab indent \
           color-output monochrome-output",
};

const SORT: Options = Options {
    flags: "bdfghiMnRrsuVcCmz",
    valued: "kt",
    long: "reverse unique numeric-sort human-numeric-sort version-sort general-numeric-sort \
           month-sort key field-separator ignore-case ignore-leading-blanks stable check merge",
};
const UNIQ: Options = Options {
    flags: "cdiuD",
    valued: "fsw",
    long: "count repeated unique ignore-case skip-fields skip-chars check-chars",
};
const RG: Options = Options {
    flags: "aFHIiLlNnoPpqSsUuvwx.0cbh",
    valued: "ABCEefgjmMtTrd",
    long: "files files-with-matches files-without-match hidden no-hidden no-ignore no-ignore-vcs \
           heading no-heading line-number no-line-number glob iglob type type-not type-list count \
           count-matches context after-context before-context max-count max-depth only-matching \
           word-regexp line-regexp fixed-strings ignore-case smart-case case-sensitive multiline \
           multiline-dotall pcre2 sort sortr json stats color with-filename no-filename replace \
           trim vimgrep follow null invert-match regexp no-messages column max-columns passthru \
           quiet text no-config",
};
const TREE: Options = Options {
    // Some versions read on after the letter of an option that takes a value.
    flags: "adfiLlrtCDhpsugFIPnJ",
    valued: "",
    long: "gitignore dirsfirst noreport prune filelimit matchdirs ignore-case",
};
const FILE: Options = Options {
    flags: "biLhk",
    valued: "",
    long: "brief mime mime-type mime-encoding dereference",
};
const FIND: &str = "name iname path ipath wholename iwholename regex iregex regextype type xtype \
    maxdepth mindepth size mtime mmin atime amin ctime cmin newer empty not and or a o prune \
    print print0 printf ls follow L H P E user group perm readable writable executable true \
    false quit xdev mount daystart links samefile inum nouser nogroup depth";

/// The options of a program that are known to be harmless.
pub(super) struct Options {
    pub flags: &'static str,
    /// Letters that take a value, in the same word or the next.
    pub valued: &'static str,
    pub long: &'static str,
}

impl Options {
    /// Whether every word that looks like an option is a known one, written out in full: many
    /// programs take a shortened name too. What follows `--` is looked at as well, since `--`
    /// can be the value of the option before it.
    pub fn allow(&self, words: &[Word]) -> bool {
        words.iter().all(|word| self.allows(&word.text))
    }

    fn allows(&self, word: &str) -> bool {
        if word == "--" {
            return true;
        }
        if let Some(long) = word.strip_prefix("--") {
            let name = long.split_once('=').map_or(long, |(name, _)| name);
            return is_listed(self.long, name);
        }
        let Some(letters) = word.strip_prefix('-') else {
            return true;
        };
        // `-` is the standard input.
        for (at, letter) in letters.char_indices() {
            if self.valued.contains(letter) {
                // A program for which the number is optional reads on after the letter.
                let value = &letters[at + letter.len_utf8()..];
                return !"ABC".contains(letter) || value.bytes().all(|byte| byte.is_ascii_digit());
            }
            if !self.flags.contains(letter) {
                return false;
            }
        }
        true
    }
}

pub(super) fn is_listed(list: &str, name: &str) -> bool {
    list.split_whitespace().any(|known| known == name)
}

/// A word as the program gets it.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Word {
    pub text: String,
    /// The shell puts file names in its place.
    pub glob: bool,
}

impl Word {
    pub fn is_option(&self) -> bool {
        self.text.starts_with('-') && self.text != "-"
    }
}

/// `at_root`: the shell stands in the folder of the thread, whose repository the user knows.
/// Git runs what the configuration of a repository names.
pub(super) fn only_reads(command: &str, at_root: bool) -> bool {
    if command.len() > MAX_COMMAND {
        return false;
    }
    let Some(calls) = split(command) else {
        return false;
    };
    let moves = calls.iter().any(|call| call[0].text == "cd");
    !calls.is_empty()
        && calls.iter().all(|call| {
            let (program, words) = (call[0].text.as_str(), &call[1..]);
            // A file could be named like an option.
            let hides = |word: &Word| word.glob && word.text.starts_with(['-', '*', '?', '[', '^']);
            !call[0].glob
                && !call.iter().any(hides)
                && match program {
                    "git" => at_root && !moves && git::only_reads(words),
                    _ => is_reader(program, words),
                }
        })
}

fn is_reader(program: &str, words: &[Word]) -> bool {
    let free = |words: &[Word]| !words.iter().any(Word::is_option);
    match program {
        "cd" => words.len() <= 1 && free(words),
        "sort" => SORT.allow(words) && free_after_end(words),
        // A second file is written to.
        "uniq" => UNIQ.allow(words) && free_after_end(words) && words.iter().all(Word::is_option),
        "rg" => RG.allow(words),
        "grep" => GREP.allow(words),
        "jq" => JQ.allow(words) && free_after_end(words),
        "tree" => TREE.allow(words) && free_after_end(words),
        // It compiles its lists with `-C`.
        "file" => FILE.allow(words) && free_after_end(words),
        "find" => words.iter().all(|word| {
            let is_number = |rest: &str| rest.starts_with(|first: char| first.is_ascii_digit());
            let name = word.text.strip_prefix('-');
            name.is_none_or(|name| is_listed(FIND, name) || is_number(name))
        }),
        // Everything but printing lines has commands that write or run.
        "sed" => match words {
            [quiet, script, files @ ..] => {
                quiet.text == "-n" && !script.glob && prints(&script.text) && free(files)
            }
            _ => false,
        },
        "command" => matches!(words, [v, name] if v.text == "-v" && !name.is_option()),
        name if READERS.contains(&name) => words.iter().all(|word| {
            let long = word.text.strip_prefix("--").filter(|long| !long.is_empty());
            long.is_none_or(|long| {
                is_listed(
                    READER_LONG,
                    long.split_once('=').map_or(long, |(name, _)| name),
                )
            })
        }),
        name => SPEAKERS.contains(&name),
    }
}

/// Options after `--` are names of files for most programs, and nothing is lost by asking.
fn free_after_end(words: &[Word]) -> bool {
    !words.iter().any(|word| word.text == "--")
}

/// `5p`, `1,20p` or `3,$p`, several with `;`.
fn prints(script: &str) -> bool {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    script.split(';').all(|part| {
        let Some(lines) = part.trim().strip_suffix('p') else {
            return false;
        };
        match lines.split_once(',') {
            Some((from, to)) => is_number(from) && (is_number(to) || to == "$"),
            None => is_number(lines) || lines == "$",
        }
    })
}

/// The commands of a line, each with at least one word. `None` when there is anything in it that
/// is not understood.
fn split(command: &str) -> Option<Vec<Vec<Word>>> {
    let mut calls = Vec::new();
    let mut call = Vec::new();
    let mut word: Option<Word> = None;
    let mut chars = command.chars().peekable();
    while let Some(next) = chars.next() {
        match next {
            ' ' | '\t' => call.extend(word.take()),
            '\n' | ';' | '|' | '&' => {
                call.extend(word.take());
                let twice = chars.peek() == Some(&next);
                match next {
                    // Output that goes nowhere: `&>/dev/null`.
                    '&' if chars.peek() == Some(&'>') => {
                        chars.next();
                        nowhere(&mut chars, false)?;
                        continue;
                    }
                    '|' | '&' if twice => {
                        chars.next();
                    }
                    // In the background.
                    '&' => return None,
                    ';' if twice => return None,
                    _ => {}
                }
                if !call.is_empty() {
                    calls.push(std::mem::take(&mut call));
                }
            }
            '>' => {
                // The number of an output, as in `2>`.
                let is_number = |word: &Word| matches!(word.text.as_str(), "1" | "2");
                call.extend(word.take().filter(|word| !is_number(word)));
                nowhere(&mut chars, true)?;
            }
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        inner => word.text.push(printable(inner)?),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '`' => return None,
                        // At the end of a search pattern it is only itself.
                        '$' if !matches!(chars.peek(), Some('"' | '|' | ')' | ' ')) => return None,
                        '\\' => match chars.peek()? {
                            '"' | '\\' | '$' | '`' => word.text.extend(chars.next()),
                            '\n' => return None,
                            _ => word.text.push('\\'),
                        },
                        inner => word.text.push(printable(inner)?),
                    }
                }
            }
            '\\' => {
                let plain = chars.next().filter(char::is_ascii_punctuation)?;
                word.get_or_insert_default().text.push(plain);
            }
            '$' | '`' | '<' | '(' | ')' | '{' | '}' | '!' => return None,
            // A comment, or a pattern of zsh.
            '#' => return None,
            // `^` is one in zsh too: every file but the named ones.
            '*' | '?' | '[' | '^' => {
                let word = word.get_or_insert_default();
                word.glob = true;
                word.text.push(next);
            }
            other if other.is_control() || other.is_whitespace() => return None,
            other => word.get_or_insert_default().text.push(other),
        }
    }
    call.extend(word);
    if !call.is_empty() {
        calls.push(call);
    }
    Some(calls)
}

/// Text inside quotes. What a terminal or a reader could be fooled with is not understood.
fn printable(inner: char) -> Option<char> {
    (!inner.is_control() || matches!(inner, '\n' | '\t')).then_some(inner)
}

/// What follows `>`, when it writes no file: `/dev/null`, or another output with `&1`.
fn nowhere(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, joins: bool) -> Option<()> {
    let is_joined = joins && chars.next_if_eq(&'&').is_some();
    if !is_joined {
        while chars.next_if_eq(&' ').is_some() {}
    }
    let mut target = String::new();
    while let Some(next) =
        chars.next_if(|next| !matches!(next, ' ' | '\t' | '\n' | ';' | '|' | '&'))
    {
        target.push(next);
    }
    let is_known = match is_joined {
        true => matches!(target.as_str(), "1" | "2"),
        false => target == "/dev/null",
    };
    is_known.then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(command: &str) -> bool {
        only_reads(command, true)
    }

    #[test]
    fn looking_around_needs_no_question() {
        for command in [
            "ls",
            "  ls -la src  ",
            "ls;",
            "ls\ncat a.txt\n",
            "cat a.txt | head -n 5 | wc -l",
            "cd src && ls",
            "grep -rn \"foo\\|bar$\" src",
            "grep -E 'a$|^b(c)' src/*.rs",
            "grep foo\\|bar a",
            "rg -n --glob '*.rs' 'fn \\w+' crates 2>/dev/null",
            "rg foo > /dev/null 2>&1 || echo none",
            "ls &>/dev/null",
            "find . -name '*.rs' -not -path './target/*' -mtime -7 -type f",
            "find . \\( -name '*.rs' -o -name '*.md' \\) -print",
            "sed -n '10,20p' a.txt",
            "sed -n '5p;7,$p' a.txt b.txt",
            "sort -t, -k2 -rn a.csv | uniq -c",
            "tree -L 2 -a",
            "command -v cargo",
            "echo 'rm -rf / > x; `y` $(z)'",
            "jq '.a' b.json",
            "git status",
            "cat \"a b\"c",
            "rg -n -- foo src",
            "rg -e -- src",
            "grep -rn -A3 --include='*.rs' foo .",
            "grep -- foo a",
            "echo --- a ---",
            "echo '# a'",
            "cat -- a",
            "du -sh --max-depth=1 .",
            "jq -r --arg a b '.[$a]' c.json",
        ] {
            assert!(reads(command), "{command}");
        }
    }

    #[test]
    fn anything_that_may_write_or_run_asks() {
        for command in [
            "",
            "   ",
            ";",
            "touch a",
            "rm -rf x",
            "ls && rm x",
            "ls\nrm x",
            "ls | xargs rm",
            "ls & rm x",
            "ls &",
            "ls |& tee a",
            "cat a | tee b",
            "echo x > a",
            "echo x >> a",
            "echo x >| a",
            "echo x >/dev/null2",
            "echo x >/dev/null/../a",
            "echo x >&a",
            "echo x &>a",
            "echo x &>&1",
            "echo x > '/dev/null'a",
            "echo x 2>a",
            "cat < a",
            "cat <<E\nx\nE",
            "cat <(rm x)",
            "echo $(rm x)",
            "echo `rm x`",
            "echo \"$(rm x)\"",
            "echo \"`rm x`\"",
            "echo \"${x:=y}\"",
            "echo $HOME",
            "echo $'a'",
            "(ls)",
            "{ ls; }",
            "! ls",
            "ls # rm",
            "if true; then ls; fi",
            "FOO=1 ls",
            "GIT_PAGER=x git log",
            "/bin/ls",
            "./ls",
            "\\ls\nrm a",
            "l*",
            "'ls' 'unclosed",
            "ls \"unclosed",
            "ls \\",
            "ls \\\nrm",
            "ls\rrm x",
            "ls\0",
            "ls\u{a0}x",
            "env ls",
            "time ls",
            "eval ls",
            "exec ls",
            "command ls",
            "command -v ls rm",
            "cargo test",
            "npm run x",
            "python -c 1",
            "awk 'BEGIN{system(\"x\")}'",
            "printenv",
        ] {
            assert!(!reads(command), "{command:?}");
        }
    }

    #[test]
    fn options_that_write_or_run_are_not_listed() {
        for command in [
            "sort -o a b",
            "sort -uo a b",
            "sort -oa b",
            "sort --output=a b",
            "sort --o a b",
            "sort --compress-program=x a",
            "sort a -o b",
            "sort -T . a",
            "sort -- a -o b",
            "uniq a b",
            "uniq -c a",
            "rg --pre x y",
            "rg --pre=x y",
            "rg --hostname-bin=x y",
            "rg -z x",
            "rg --search-zip x",
            "find . -delete",
            "find . -exec rm a",
            "find . -execdir rm a",
            "find . -ok rm a",
            "find . -okdir rm a",
            "find . -fprint a",
            "find . -fprintf a b",
            "find . -fls a",
            "find . -files0-from a",
            "find . '-delete'",
            "find . -del\"ete\"",
            "find . \\-delete",
            "find *",
            "sort [-]o",
            "ls -[l]",
            "tree -o a",
            "tree -Lo 2 a",
            "tree --output=a",
            "file -C -m a",
            "sed 's/a/b/' a",
            "sed -i 's/a/b/' a",
            "sed -n 'w a' b",
            "sed -n '1e' b",
            "sed -n '1,5p' -i b",
            "sed -n '/a/p' b",
            "sed -n '' b",
            "sed -n 'p' b",
            "sed -n",
            "cd a b",
            // `--` is the value of the option before it.
            "rg -e -- --pre=x y",
            "rg --regexp -- --pre=x y",
            "rg -ne -- --pre x y",
            "rg -g -- --pre=x y",
            "rg -- --pre=x y",
            "sort -t -- -o a b",
            "sort -k -- --output=a b",
            "tree -P -- -o a",
            "uniq -- -c -d",
            "uniq -f -- -c",
            "grep -e -- --filter=x y",
            "jq -- -i",
            // Programs that an alias or Claude Code can put behind the name.
            "grep --filter='*:x' a b",
            "grep --save-config a",
            "grep --pager=x a b",
            "grep -rQ a b",
            "grep -CQ a b",
            "cat --pager=x a",
            "cat -p --pager x a",
            "jq -i . a",
            "jq --in-place . a",
            // Patterns of zsh.
            "sort ^a",
            "sort a#-o*",
        ] {
            assert!(!reads(command), "{command:?}");
        }
    }

    #[test]
    fn git_is_only_trusted_in_the_folder_of_the_thread() {
        assert!(!only_reads("git status", false));
        assert!(only_reads("ls", false));
        assert!(!reads("cd sub && git status"));
        assert!(!reads("git status; cd sub"));
    }

    #[test]
    fn a_very_long_command_asks() {
        let long = |length: usize| format!("ls {}", "a".repeat(length - 3));
        assert!(reads(&long(MAX_COMMAND)));
        assert!(!reads(&long(MAX_COMMAND + 1)));
    }
}
