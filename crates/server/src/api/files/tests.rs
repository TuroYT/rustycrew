use super::*;
use rustycrew_platform::testing::{
    freeze_folder, is_root, link_file, link_folder, lock_folder, unlock_folder,
};

/// A canonical workspace root with an `outside` folder beside it.
struct Space {
    _home: tempfile::TempDir,
    root: PathBuf,
    outside: PathBuf,
}

fn space() -> Space {
    let home = tempfile::tempdir().unwrap();
    let base = path::canonicalize(home.path()).unwrap();
    let (root, outside) = (base.join("work"), base.join("outside"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    Space {
        _home: home,
        root,
        outside,
    }
}

impl Space {
    fn put(&self, path: &str, bytes: impl AsRef<[u8]>) {
        let full = self.root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, bytes).unwrap();
    }
    fn text(&self, path: &str) -> (String, String, bool) {
        match read(&self.root, path).unwrap() {
            FileContent::Text {
                text,
                version,
                truncated,
            } => (text, version, truncated),
            other => panic!("not text: {other:?}"),
        }
    }
    fn leftovers(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![self.root.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".tmp") {
                    found.push(name);
                }
                if entry.file_type().unwrap().is_dir() {
                    folders.push(entry.path());
                }
            }
        }
        found
    }
}

fn error_of<T: std::fmt::Debug>(result: Result<T, RpcError>) -> RpcError {
    result.unwrap_err()
}

#[test]
fn paths_are_normalized_and_cannot_climb_out() {
    let s = space();
    s.put("a/b.txt", "x");
    let at = locate(&s.root, "./a//../a/b.txt").unwrap();
    assert_eq!(at.parts, ["a", "b.txt"]);
    assert!(at.exists);
    assert_eq!(locate(&s.root, "").unwrap().parts, Vec::<String>::new());
    assert_eq!(locate(&s.root, ".").unwrap().full, s.root);
    for bad in ["..", "../outside/secret.txt", "a/../../outside", "a/../.."] {
        let error = error_of(locate(&s.root, bad));
        assert_eq!(error.code, ErrorCode::Invalid, "{bad}");
        assert!(error.message.contains("outside the workspace"), "{bad}");
    }
    assert_eq!(error_of(locate(&s.root, "a\0b")).code, ErrorCode::Invalid);
    assert_eq!(
        error_of(locate(&s.root, &"a/".repeat(3000))).code,
        ErrorCode::Invalid
    );
}

#[test]
fn absolute_paths_work_only_inside_the_root() {
    let s = space();
    s.put("a.txt", "x");
    let inside = format!("{}/a.txt", s.root.display());
    assert_eq!(locate(&s.root, &inside).unwrap().parts, ["a.txt"]);
    assert!(
        locate(&s.root, &s.root.display().to_string())
            .unwrap()
            .parts
            .is_empty()
    );
    let outside = format!("{}/secret.txt", s.outside.display());
    assert!(
        error_of(locate(&s.root, &outside))
            .message
            .contains("outside")
    );
    // A sibling whose name starts with the root's name.
    let sibling = format!("{}-other/x", s.root.display());
    assert_eq!(error_of(locate(&s.root, &sibling)).code, ErrorCode::Invalid);
}

#[test]
fn links_inside_the_workspace_work_and_links_out_do_not() {
    let s = space();
    s.put("real/inner.txt", "hello");
    link_folder(&s.root.join("real"), &s.root.join("alias"));
    link_folder(&s.outside, &s.root.join("escape"));
    assert_eq!(s.text("alias/inner.txt").0, "hello");
    let mut escapes = vec!["escape", "escape/secret.txt"];
    if link_file(s.outside.join("secret.txt"), s.root.join("steal.txt")) {
        escapes.push("steal.txt");
        let inner = Path::new("real").join("inner.txt");
        assert!(link_file(inner, s.root.join("file-link")));
        assert!(link_file("nowhere", s.root.join("dangling")));
        assert!(link_file("loop-b", s.root.join("loop-a")));
        assert!(link_file("loop-a", s.root.join("loop-b")));
        assert_eq!(s.text("file-link").0, "hello");
        let dangling = error_of(read(&s.root, "dangling"));
        assert!(dangling.message.contains("does not exist"));
        assert_eq!(error_of(read(&s.root, "loop-a")).code, ErrorCode::External);
    }
    for &bad in &escapes {
        let error = error_of(read(&s.root, bad));
        assert_eq!(error.code, ErrorCode::Invalid, "{bad}");
        assert!(
            error.message.contains("outside the workspace"),
            "{bad}: {}",
            error.message
        );
    }
    // Writing through them is refused the same way, and the outside file is untouched.
    escapes.push("escape/new.txt");
    for bad in escapes {
        let error = error_of(write(&s.root, bad, "pwned", None));
        assert_eq!(error.code, ErrorCode::Invalid, "{bad}");
    }
    assert_eq!(
        fs::read_to_string(s.outside.join("secret.txt")).unwrap(),
        "secret"
    );
    assert!(!s.outside.join("new.txt").exists());
}

#[test]
fn a_file_in_the_middle_of_a_path_is_not_a_folder() {
    let s = space();
    s.put("a.txt", "x");
    let error = error_of(read(&s.root, "a.txt/b"));
    assert!(
        error.message.contains("a.txt is not a folder"),
        "{}",
        error.message
    );
    assert_eq!(
        error_of(write(&s.root, "a.txt/b", "x", None)).code,
        ErrorCode::Invalid
    );
}

#[test]
fn listings_put_folders_first_and_hide_git() {
    let s = space();
    s.put("b.txt", "");
    s.put("A.txt", "");
    // The usual file systems of macOS and Windows do not tell a.txt from A.txt.
    let both_cases = cfg!(target_os = "linux");
    if both_cases {
        s.put("a.txt", "");
    }
    s.put("é.txt", "");
    s.put("zed/inner.txt", "");
    s.put("Beta/x", "");
    s.put(".hidden", "");
    fs::create_dir(s.root.join(".git")).unwrap();
    link_folder(&s.root.join("zed"), &s.root.join("link-to-folder"));
    link_folder(&s.outside, &s.root.join("link-out"));
    link_folder(&s.outside.join("gone"), &s.root.join("broken"));

    let list = list(&s.root, "").unwrap();
    let names: Vec<_> = list.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
    let mut expected = vec![
        ("Beta", true),
        ("link-to-folder", true),
        ("zed", true),
        (".hidden", false),
        // Case does not decide the order, so A and a sit together, capital first.
        ("A.txt", false),
        ("a.txt", false),
        ("b.txt", false),
        ("broken", false),
        ("link-out", false),
        // Letters with accents sort by code point, after plain ones.
        ("é.txt", false),
    ];
    expected.retain(|(name, _)| both_cases || *name != "a.txt");
    assert_eq!(names, expected);
    assert!(list.iter().all(|e| e.name != ".git"));
}

#[test]
fn a_git_file_of_a_worktree_is_hidden_too() {
    let s = space();
    s.put(".git", "gitdir: /elsewhere");
    s.put("a", "");
    let names: Vec<_> = list(&s.root, "")
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["a"]);
}

#[test]
fn listed_paths_are_relative_to_the_workspace() {
    let s = space();
    s.put("src/deep/x.rs", "");
    link_folder(&s.root.join("src"), &s.root.join("alias"));
    let paths = |folder: &str| -> Vec<String> {
        list(&s.root, folder)
            .unwrap()
            .into_iter()
            .map(|e| e.path)
            .collect()
    };
    assert_eq!(paths("src"), ["src/deep"]);
    assert_eq!(paths("src/deep/"), ["src/deep/x.rs"]);
    assert_eq!(paths("alias/deep"), ["alias/deep/x.rs"]);
    assert_eq!(paths("./src/../src"), ["src/deep"]);
    assert!(list(&s.root, "src/deep").unwrap().iter().all(|e| !e.is_dir));
}

#[test]
fn listing_errors_are_readable() {
    let s = space();
    s.put("a.txt", "");
    fs::create_dir(s.root.join("empty")).unwrap();
    assert!(list(&s.root, "empty").unwrap().is_empty());
    assert_eq!(error_of(list(&s.root, "nope")).code, ErrorCode::NotFound);
    let file = error_of(list(&s.root, "a.txt"));
    assert!(file.message.contains("not a folder"), "{}", file.message);
    let locked = s.root.join("locked");
    fs::create_dir(&locked).unwrap();
    lock_folder(&locked);
    let denied = list(&s.root, "locked");
    unlock_folder(&locked);
    if !is_root() {
        assert!(error_of(denied).message.contains("not allowed"));
    }
}

/// Ways out of the workspace, or into its `.git`, that only Windows has.
#[cfg(windows)]
#[test]
fn windows_paths_cannot_escape_either() {
    let s = space();
    s.put("a.txt", "x");
    s.put("sub/b.txt", "x");
    s.put(".git/config", "[core]");
    let root = s.root.display().to_string();
    let drive = &root[..2];
    let outside = s.outside.join("secret.txt").display().to_string();
    for bad in [
        r"..\outside\secret.txt".to_owned(),
        r"sub\..\..\outside\secret.txt".to_owned(),
        r"\Windows\win.ini".to_owned(),
        "/Windows/win.ini".to_owned(),
        format!("{drive}a.txt"),
        format!("{drive}..\\outside\\secret.txt"),
        r"\\localhost\C$\Windows\win.ini".to_owned(),
        r"\\.\C:".to_owned(),
        format!(r"\\?\{outside}"),
        outside,
        "a.txt:stream".to_owned(),
        "a.txt::$DATA".to_owned(),
        "sub::$INDEX_ALLOCATION/b.txt".to_owned(),
        "NUL".to_owned(),
        "con.txt".to_owned(),
        "sub/COM1".to_owned(),
        "a.txt.".to_owned(),
        "a.txt ".to_owned(),
    ] {
        let read = error_of(read(&s.root, &bad));
        assert_eq!(read.code, ErrorCode::Invalid, "{bad}: {read:?}");
        let written = error_of(write(&s.root, &bad, "pwned", None));
        assert_eq!(written.code, ErrorCode::Invalid, "{bad}: {written:?}");
    }
    // The same place in the other ways to write it.
    for same in [
        r"SUB\B.TXT".to_owned(),
        format!("{}/Sub/b.txt", root.to_lowercase()),
        format!(r"\\?\{root}\sub\b.txt"),
    ] {
        assert_eq!(
            locate(&s.root, &same).unwrap().parts,
            ["sub", "b.txt"],
            "{same}"
        );
    }
    let mut hidden = vec![r".GIT\config", ".git./config", ".Git/hooks/post-commit"];
    if s.root.join("GIT~1").exists() {
        hidden.push("GIT~1/config");
    }
    for path in hidden {
        let version = version_of(b"[core]");
        error_of(write(&s.root, path, "x", Some(&version)));
        error_of(write(&s.root, path, "x", None));
    }
    let config = fs::read_to_string(s.root.join(".git/config")).unwrap();
    assert_eq!(config, "[core]");
    assert!(!s.root.join(".git/hooks").exists());
}

#[test]
fn small_text_comes_whole_with_its_content_hash() {
    let s = space();
    s.put("a.txt", "héllo\r\nworld\n");
    let (text, version, truncated) = s.text("a.txt");
    assert_eq!(text, "héllo\r\nworld\n");
    assert!(!truncated);
    assert_eq!(version, version_of("héllo\r\nworld\n".as_bytes()));
    assert_eq!(version, crate::util::sha256_hex("héllo\r\nworld\n"));
    s.put("empty.txt", "");
    assert_eq!(s.text("empty.txt"), (String::new(), version_of(b""), false));
}

#[test]
fn the_text_limit_is_exact() {
    let s = space();
    s.put("exact.txt", "a".repeat(TEXT_LIMIT));
    let (text, _, truncated) = s.text("exact.txt");
    assert_eq!((text.len(), truncated), (TEXT_LIMIT, false));

    let over = "a".repeat(TEXT_LIMIT) + "b";
    s.put("over.txt", &over);
    let (text, version, truncated) = s.text("over.txt");
    assert_eq!((text.len(), truncated), (TEXT_LIMIT, true));
    assert_eq!(
        version,
        version_of(over.as_bytes()),
        "the version covers the whole file"
    );
}

#[test]
fn a_cut_in_the_middle_of_a_character_drops_that_character() {
    let s = space();
    // One byte, then two-byte characters: the limit falls between the two bytes of one.
    let body = format!("a{}", "é".repeat(TEXT_LIMIT));
    s.put("multi.txt", &body);
    let (text, version, truncated) = s.text("multi.txt");
    assert!(truncated);
    assert_eq!(text.len(), TEXT_LIMIT - 1);
    assert!(text.ends_with('é'));
    assert_eq!(version, version_of(body.as_bytes()));

    // Four-byte characters, every possible split.
    for lead in 0..4 {
        let body = format!("{}{}", "a".repeat(TEXT_LIMIT - 4 + lead), "👩".repeat(3));
        s.put("emoji.txt", &body);
        let (text, _, truncated) = s.text("emoji.txt");
        assert!(truncated, "{lead}");
        assert!(
            text.len() <= TEXT_LIMIT && text.len() >= TEXT_LIMIT - 3,
            "{lead}"
        );
        assert!(text.chars().all(|c| c == 'a' || c == '👩'));
    }
}

#[test]
fn invalid_text_and_nul_bytes_are_binary() {
    let s = space();
    s.put("latin1.txt", b"caf\xe9 au lait");
    s.put("zero.bin", b"ab\0cd");
    s.put(
        "late-invalid.txt",
        [b"a".repeat(100_000), vec![0xff], b"b".repeat(10)].concat(),
    );
    for name in ["latin1.txt", "zero.bin", "late-invalid.txt"] {
        let found = read(&s.root, name).unwrap();
        assert!(
            matches!(found, FileContent::Binary { .. }),
            "{name}: {found:?}"
        );
    }
    assert_eq!(
        read(&s.root, "zero.bin").unwrap(),
        FileContent::Binary { size: 5 }
    );
    // A truncated file that is not UTF-8 before the cut is still binary.
    let mut bad = vec![b'a'; TEXT_LIMIT + 10];
    bad[1000] = 0xff;
    s.put("bad-then-long", bad);
    assert!(matches!(
        read(&s.root, "bad-then-long").unwrap(),
        FileContent::Binary { .. }
    ));
}

#[test]
fn images_are_sent_up_to_their_limit() {
    let s = space();
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), b"0123"].concat();
    s.put("a.png", &png);
    let FileContent::Image { mime, data } = read(&s.root, "a.png").unwrap() else {
        panic!("not an image")
    };
    assert_eq!(mime, "image/png");
    assert_eq!(STANDARD.decode(data).unwrap(), png);

    for (name, head, mime) in [
        ("a.jpg", b"\xff\xd8\xff\xe0data".to_vec(), "image/jpeg"),
        ("a.gif", b"GIF89a....".to_vec(), "image/gif"),
        (
            "a.webp",
            b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec(),
            "image/webp",
        ),
    ] {
        s.put(name, head);
        let FileContent::Image { mime: found, .. } = read(&s.root, name).unwrap() else {
            panic!("{name} is not an image")
        };
        assert_eq!(found, mime);
    }
    // A RIFF file that is not a picture is just binary data.
    s.put("a.wav", b"RIFF\x00\x00\x00\x00WAVEfmt \0");
    assert!(matches!(
        read(&s.root, "a.wav").unwrap(),
        FileContent::Binary { .. }
    ));

    for (size, sent) in [(IMAGE_LIMIT, true), (IMAGE_LIMIT + 1, false)] {
        let file = File::create(s.root.join("big.png")).unwrap();
        (&file).write_all(b"\x89PNG\r\n\x1a\n").unwrap();
        file.set_len(size).unwrap();
        let found = read(&s.root, "big.png").unwrap();
        assert_eq!(matches!(found, FileContent::Image { .. }), sent, "{size}");
        if !sent {
            assert_eq!(found, FileContent::Binary { size });
        }
    }
}

#[test]
fn things_that_are_not_files_are_refused_without_blocking() {
    let s = space();
    fs::create_dir(s.root.join("folder")).unwrap();
    assert!(
        error_of(read(&s.root, "folder"))
            .message
            .contains("not a regular file")
    );
    assert!(
        error_of(read(&s.root, ""))
            .message
            .contains("not a regular file")
    );
    assert_eq!(error_of(read(&s.root, "missing")).code, ErrorCode::NotFound);
    let fifo = s.root.join("pipe");
    let make = || std::process::Command::new("mkfifo").arg(&fifo).status();
    // Windows keeps its devices out of folders: their names are refused.
    if cfg!(unix) && make().is_ok_and(|status| status.success()) {
        assert!(
            error_of(read(&s.root, "pipe"))
                .message
                .contains("not a regular file")
        );
        assert!(
            error_of(write(&s.root, "pipe", "x", Some("v")))
                .message
                .contains("not a regular file")
        );
    }
}

#[test]
fn a_new_file_is_created_with_its_folders_and_a_matching_version() {
    let s = space();
    let version = write(&s.root, "new/deep/file.txt", "héllo", None).unwrap();
    assert_eq!(
        fs::read_to_string(s.root.join("new/deep/file.txt")).unwrap(),
        "héllo"
    );
    assert_eq!(s.text("new/deep/file.txt").1, version);
    assert!(s.leftovers().is_empty());
    let empty = write(&s.root, "empty.txt", "", None).unwrap();
    assert_eq!(empty, version_of(b""));
}

#[test]
fn saving_needs_the_version_that_was_read() {
    let s = space();
    s.put("a.txt", "one");
    let version = s.text("a.txt").1;

    let exists = error_of(write(&s.root, "a.txt", "two", None));
    assert_eq!(exists.code, ErrorCode::Conflict);
    assert!(exists.message.contains("already exists"));

    let second = write(&s.root, "a.txt", "two", Some(&version)).unwrap();
    assert_eq!(s.text("a.txt"), ("two".into(), second.clone(), false));

    // Someone else changed it meanwhile.
    fs::write(s.root.join("a.txt"), "three").unwrap();
    let stale = error_of(write(&s.root, "a.txt", "mine", Some(&second)));
    assert_eq!(stale.code, ErrorCode::Conflict);
    assert!(stale.message.contains("changed on disk"));
    assert_eq!(fs::read_to_string(s.root.join("a.txt")).unwrap(), "three");

    // Deleted meanwhile.
    fs::remove_file(s.root.join("a.txt")).unwrap();
    let gone = error_of(write(&s.root, "a.txt", "mine", Some(&second)));
    assert_eq!(gone.code, ErrorCode::Conflict);
    assert!(gone.message.contains("deleted or renamed"));
    assert!(!s.root.join("a.txt").exists());
    assert!(s.leftovers().is_empty());
}

#[test]
fn saving_keeps_the_mode_and_writes_through_links_inside() {
    let s = space();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        s.put("run.sh", "#!/bin/sh\n");
        let script = s.root.join("run.sh");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o750)).unwrap();
        let version = s.text("run.sh").1;
        write(&s.root, "run.sh", "#!/bin/sh\necho hi\n", Some(&version)).unwrap();
        let mode = fs::metadata(script).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
    }

    s.put("real.txt", "old");
    if !link_file("real.txt", s.root.join("link.txt")) {
        return;
    }
    let version = s.text("link.txt").1;
    write(&s.root, "link.txt", "new", Some(&version)).unwrap();
    assert!(
        fs::symlink_metadata(s.root.join("link.txt"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(s.root.join("real.txt")).unwrap(), "new");
}

#[test]
fn read_only_files_and_git_internals_are_not_saved() {
    let s = space();
    s.put("locked.txt", "x");
    let version = s.text("locked.txt").1;
    let set_read_only = |is_read_only: bool| {
        let file = s.root.join("locked.txt");
        let mut rights = fs::metadata(&file).unwrap().permissions();
        rights.set_readonly(is_read_only);
        fs::set_permissions(file, rights).unwrap();
    };
    set_read_only(true);
    let error = error_of(write(&s.root, "locked.txt", "y", Some(&version)));
    assert!(error.message.contains("read-only"), "{}", error.message);
    assert_eq!(fs::read_to_string(s.root.join("locked.txt")).unwrap(), "x");
    set_read_only(false);

    for path in [".git/hooks/pre-commit", "sub/.git/config", ".git"] {
        let error = error_of(write(&s.root, path, "x", None));
        assert!(error.message.contains(".git"), "{path}");
    }
    assert_eq!(
        error_of(write(&s.root, "", "x", None)).code,
        ErrorCode::Invalid
    );
    assert_eq!(
        error_of(write(&s.root, "../x", "x", None)).code,
        ErrorCode::Invalid
    );
}

#[test]
fn text_beyond_the_limit_is_refused_and_so_is_replacing_a_larger_file() {
    let s = space();
    let ok = "a".repeat(TEXT_LIMIT);
    write(&s.root, "ok.txt", &ok, None).unwrap();
    let error = error_of(write(&s.root, "big.txt", &(ok.clone() + "b"), None));
    assert_eq!(error.code, ErrorCode::Invalid);
    assert!(!s.root.join("big.txt").exists());

    // A file cut by `read` must never be saved back over the real one.
    s.put("large.txt", ok + "b");
    let (_, version, truncated) = s.text("large.txt");
    assert!(truncated);
    let error = error_of(write(&s.root, "large.txt", "short", Some(&version)));
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(
        fs::metadata(s.root.join("large.txt")).unwrap().len(),
        TEXT_LIMIT as u64 + 1
    );
}

#[test]
fn a_failed_save_leaves_the_old_file_and_no_temporary_file() {
    let s = space();
    s.put("dir/a.txt", "old");
    let version = s.text("dir/a.txt").1;
    let folder = s.root.join("dir");
    freeze_folder(&folder);
    let result = write(&s.root, "dir/a.txt", "new", Some(&version));
    unlock_folder(&folder);
    if !is_root() {
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "old");
    }
    assert!(s.leftovers().is_empty());
}

#[test]
fn two_saves_with_the_same_version_cannot_both_win() {
    let s = space();
    s.put("a.txt", "start");
    let version = s.text("a.txt").1;
    let root = std::sync::Arc::new(s.root.clone());
    let workers: Vec<_> = (0..8)
        .map(|n| {
            let (root, version) = (root.clone(), version.clone());
            std::thread::spawn(move || {
                write(&root, "a.txt", &format!("writer {n}"), Some(&version))
            })
        })
        .collect();
    let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| e.code == ErrorCode::Conflict)
    );
    assert!(
        fs::read_to_string(s.root.join("a.txt"))
            .unwrap()
            .starts_with("writer ")
    );
    assert!(s.leftovers().is_empty());
}

#[test]
fn media_is_told_by_its_first_bytes() {
    let ftyp = |brands: &str| {
        let mut bytes = ((brands.len() + 12) as u32).to_be_bytes().to_vec();
        bytes.extend(b"ftyp");
        bytes.extend(&brands.as_bytes()[..4]);
        bytes.extend([0; 4]);
        bytes.extend(&brands.as_bytes()[4..]);
        bytes
    };
    for (head, path, expected) in [
        (ftyp("isomavc1"), "a.mp4", Some("video/mp4")),
        (ftyp("isom"), "a.m4a", Some("audio/mp4")),
        (ftyp("M4A isom"), "a.mp4", Some("audio/mp4")),
        (ftyp("qt  "), "a.mov", Some("video/quicktime")),
        (ftyp("avifmif1"), "a.avif", Some("image/avif")),
        (ftyp("mif1avif"), "a.avif", Some("image/avif")),
        (ftyp("heicmif1"), "a.heic", Some("image/heic")),
        (b"\0\0\x10\0moov".to_vec(), "a.mov", Some("video/quicktime")),
        (
            b"\x1aE\xdf\xa3..webm".to_vec(),
            "a.webm",
            Some("video/webm"),
        ),
        (
            b"\x1aE\xdf\xa3..webm".to_vec(),
            "a.weba",
            Some("audio/webm"),
        ),
        (
            b"\x1aE\xdf\xa3..matroska".to_vec(),
            "a.mkv",
            Some("video/x-matroska"),
        ),
        (b"OggS".to_vec(), "a.opus", Some("audio/ogg")),
        (b"OggS".to_vec(), "a.ogv", Some("video/ogg")),
        (b"fLaC".to_vec(), "a.flac", Some("audio/flac")),
        (b"ID3\x04".to_vec(), "a.mp3", Some("audio/mpeg")),
        (b"\xff\xfb\x90".to_vec(), "a.mp3", Some("audio/mpeg")),
        (b"\xff\xf1\x50".to_vec(), "a.aac", Some("audio/aac")),
        (b"RIFF1234WAVE".to_vec(), "a.wav", Some("audio/wav")),
        (b"RIFF1234WEBP".to_vec(), "a.webp", Some("image/webp")),
        (b"GIF89a".to_vec(), "a.gif", Some("image/gif")),
        (b"BM1234\0\0\0\0".to_vec(), "a.bmp", Some("image/bmp")),
        (b"BM is a text".to_vec(), "a.bmp", None),
        (b"<svg/>".to_vec(), "a.png", None),
        (b"<!DOCTYPE html>".to_vec(), "a.mp4", None),
        (b"\xff\xfe<\0".to_vec(), "a.mp3", None),
        (b"RIFF1234".to_vec(), "a.wav", None),
        (b"\0\0\0".to_vec(), "a.mp4", None),
        // A list of brands that claims more than there is.
        (b"\xff\xff\xff\xffftyp".to_vec(), "a.mp4", Some("video/mp4")),
        (Vec::new(), "a.mp4", None),
    ] {
        let found = media_type(&head, path);
        assert_eq!(found, expected, "{path} {head:?}");
        if let Some(mime) = found {
            assert!(rustycrew_proto::MEDIA_TYPES.contains(&mime), "{mime}");
        }
    }
}

#[test]
fn media_is_opened_at_its_start_and_never_through_dots() {
    let s = space();
    s.put("dir/a.png", b"\x89PNG\r\n\x1a\nrest");
    let (mut file, info) = open_media(&s.root, "dir/a.png").unwrap();
    let mut all = Vec::new();
    file.read_to_end(&mut all).unwrap();
    assert_eq!(all.len() as u64, info.size);
    assert_eq!(info.mime.as_deref(), Some("image/png"));
    assert!(info.modified > 0);
    for path in ["dir/../dir/a.png", "../outside/secret.txt", ".."] {
        assert_eq!(
            error_of(open_media(&s.root, path).map(|_| ())).code,
            ErrorCode::Invalid,
            "{path}"
        );
    }
    if link_file(s.outside.join("secret.txt"), s.root.join("out.png")) {
        assert!(open_media(&s.root, "out.png").is_err());
    }
    // A folder that leads out hides what is below it.
    link_folder(&s.outside, &s.root.join("away"));
    assert!(open_media(&s.root, "away/secret.txt").is_err());
    assert!(open_media(&s.root, "dir").is_err());
}
