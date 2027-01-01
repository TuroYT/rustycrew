//! The commands of Git that only read.

use super::shell::{Options, Word, is_listed};

/// Of `log`, `show`, `diff` and what is built on them. `--output` and `--ext-diff` are missing.
const HISTORY: Options = Options {
    flags: "pusiwbcmzrtRaEFP0123456789",
    valued: "nUSGLMCB",
    long: "oneline stat numstat shortstat name-only name-status graph all decorate no-decorate \
           format pretty abbrev-commit abbrev no-merges merges first-parent reverse since until \
           after before author committer grep invert-grep max-count skip follow patch no-patch \
           unified cached staged word-diff color no-color ignore-all-space ignore-space-change \
           ignore-blank-lines diff-filter find-renames find-copies no-renames no-ext-diff \
           no-textconv summary date branches tags remotes merge-base check minimal patience \
           histogram relative left-right cherry-pick topo-order date-order raw count objects \
           function-context pickaxe-regex no-prefix exit-code quiet boundary not stdin",
};
const STATUS: Options = Options {
    flags: "sbvzuno",
    valued: "",
    long: "short branch porcelain long untracked-files ignored show-stash ahead-behind \
           no-ahead-behind renames no-renames verbose",
};
const BLAME: Options = Options {
    flags: "wslefnpctb",
    valued: "LMC",
    long: "date line-porcelain porcelain show-email show-name show-number ignore-rev root",
};
const REV_PARSE: Options = Options {
    flags: "q",
    valued: "",
    long: "show-toplevel abbrev-ref verify short git-dir git-common-dir absolute-git-dir \
           is-inside-work-tree is-bare-repository show-prefix show-cdup symbolic-full-name quiet \
           all branches tags remotes",
};
const LS_FILES: Options = Options {
    flags: "cdmoiszukvt",
    valued: "x",
    long: "others cached modified deleted exclude-standard stage error-unmatch full-name ignored \
           unmerged eol",
};
const LS_TREE: Options = Options {
    flags: "rdtlz",
    valued: "",
    long: "name-only name-status full-tree long full-name abbrev object-only",
};
/// `-O` opens what it finds in a program.
const GREP: Options = Options {
    flags: "nilLcwEFPGvhHoIpWaqz0123456789",
    valued: "eABCmf",
    long: "line-number ignore-case files-with-matches files-without-match name-only count \
           word-regexp cached untracked heading break show-function function-context and or not \
           all-match extended-regexp fixed-strings perl-regexp basic-regexp max-depth context \
           after-context before-context only-matching invert-match text column full-name quiet \
           color no-color",
};
const DESCRIBE: Options = Options {
    flags: "",
    valued: "",
    long: "tags always all abbrev dirty broken long match exclude contains exact-match \
           first-parent candidates",
};
const MERGE_BASE: Options = Options {
    flags: "a",
    valued: "",
    long: "all is-ancestor fork-point octopus independent",
};
const CAT_FILE: Options = Options {
    flags: "tspe",
    valued: "",
    long: "",
};
const SHORTLOG: Options = Options {
    flags: "snec",
    valued: "",
    long: "summary numbered email all since until no-merges author",
};
const BRANCH: Options = Options {
    flags: "avr",
    valued: "",
    long: "show-current all remotes list merged no-merged contains no-contains sort format verbose \
           no-color points-at",
};

/// `words` is what follows `git`.
pub(super) fn only_reads(words: &[Word]) -> bool {
    let words = match words {
        [first, rest @ ..] if first.text == "--no-pager" => rest,
        words => words,
    };
    let [command, words @ ..] = words else {
        return false;
    };
    if command.glob {
        return false;
    }
    let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    let plain = |words: &[Word]| !words.iter().any(|word| word.is_option() || word.glob);
    match command.text.as_str() {
        "log" | "show" | "diff" | "rev-list" => HISTORY.allow(words),
        "status" => STATUS.allow(words),
        "blame" => BLAME.allow(words),
        "rev-parse" => REV_PARSE.allow(words),
        "ls-files" => LS_FILES.allow(words),
        "ls-tree" => LS_TREE.allow(words),
        "grep" => GREP.allow(words),
        "describe" => DESCRIBE.allow(words),
        "merge-base" => MERGE_BASE.allow(words),
        "cat-file" => CAT_FILE.allow(words),
        "shortlog" => SHORTLOG.allow(words),
        // With a name, it makes one.
        "branch" => {
            let is_option = |word: &Word| word.is_option() && word.text != "--";
            BRANCH.allow(words) && words.iter().all(is_option)
        }
        "tag" => match words {
            [] => true,
            [list, names @ ..] => {
                let is_sort = |word: &Word| word.text.starts_with("--sort=");
                is_listed("-l --list", &list.text)
                    && names.iter().all(|word| is_sort(word) || !word.is_option())
            }
        },
        "remote" => match texts[..] {
            [] | ["-v"] => true,
            ["get-url", _] => plain(words),
            _ => false,
        },
        "stash" => match words {
            [what, words @ ..] if what.text == "show" => HISTORY.allow(words),
            _ => texts == ["list"],
        },
        "reflog" => match words {
            [] => true,
            [what, words @ ..] => what.text == "show" && HISTORY.allow(words),
        },
        "worktree" => texts == ["list"],
        "config" => matches!(texts[..], ["--get", _]) && plain(&words[1..]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::claude::guard::shell::only_reads;

    #[test]
    fn reading_a_repository_needs_no_question() {
        for command in [
            "git status --short",
            "git --no-pager log --oneline -20",
            "git log -n5 --format='%h %s' -- src",
            "git diff HEAD~1 --stat",
            "git diff --cached",
            "git show HEAD:src/main.rs | head -20",
            "git blame -L 1,5 a.rs",
            "git branch -a",
            "git branch --show-current",
            "git tag",
            "git tag -l 'v1*' --sort=-creatordate",
            "git remote -v",
            "git remote get-url origin",
            "git stash list",
            "git stash show -p",
            "git reflog",
            "git grep -n foo",
            "git rev-parse --abbrev-ref HEAD",
            "git config --get user.name",
            "git ls-files -o --exclude-standard",
        ] {
            assert!(only_reads(command, true), "{command}");
        }
    }

    #[test]
    fn whatever_changes_it_or_runs_a_program_asks() {
        for command in [
            "git",
            "git commit -m x",
            "git push",
            "git fetch",
            "git checkout a",
            "git -C x status",
            "git -c core.fsmonitor=x status",
            "git --git-dir=x status",
            "git --exec-path=x status",
            "git diff --output=a",
            "git diff --output a",
            "git diff --outp=a",
            "git log --ext-diff",
            "git diff --ext",
            "git grep -O foo",
            "git grep -nOvi foo",
            "git grep --open-files-in-pager=x foo",
            "git grep --open foo",
            "git branch new",
            "git branch -D old",
            "git branch -a new",
            "git branch --list a new",
            "git tag v1",
            "git tag -d v1",
            "git tag -l -d v1",
            "git remote add a b",
            "git remote get-url --all",
            "git remote update",
            "git stash",
            "git stash pop",
            "git stash list x",
            "git reflog expire --all",
            "git worktree add x",
            "git config user.name x",
            "git config --get a b",
            "git config --unset a",
            "git grep -e -- -Ox",
            "git grep -ne -- -Ox",
            "git grep --and -- --open-files-in-pager=x",
            "git log -S -- --output=a",
            "git log --grep -- --output=a",
            "git log -- --output=a",
            "git diff -S -- --ext-diff",
            "git branch -- -a",
            "git s*",
            "git alias-of-mine",
        ] {
            assert!(!only_reads(command, true), "{command}");
        }
    }
}
