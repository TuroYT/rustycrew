//! Tells the files of tests from the rest by their path, as projects usually name them.

/// Folders whose files are tests, or what tests are fed with.
const FOLDERS: [&str; 20] = [
    "__fixtures__",
    "__mocks__",
    "__snapshots__",
    "__test__",
    "__tests__",
    "cypress",
    "e2e",
    "evals",
    "fakes",
    "fixture",
    "fixtures",
    "mock",
    "mocks",
    "spec",
    "specs",
    "stubs",
    "test",
    "testdata",
    "testfixtures",
    "tests",
];
/// Words before the extension: `a.test.ts`.
const PARTS: [&str; 14] = [
    "cy", "e2e", "eval", "fake", "fakes", "fixture", "fixtures", "mock", "mocks", "spec",
    "stories", "stub", "stubs", "test",
];
/// Ends of a name, in lower case: `a_test.go`.
const ENDS: [&str; 6] = [
    "_test",
    "_tests",
    "_spec",
    "_unittest",
    "_unittests",
    ".tests",
];
/// Ends of the name of a class, where the case tells `FooTest` from `latest`.
// not translated
const CLASS_ENDS: [&str; 3] = ["Test", "Tests", "Spec"];
const CLASS_EXTENSIONS: [&str; 10] = [
    "java", "kt", "kts", "scala", "groovy", "cs", "php", "swift", "m", "mm",
];
const NAMES: [&str; 6] = [
    "conftest.py",
    "jest.setup.js",
    "jest.setup.ts",
    "tests.py",
    "tests.rs",
    "vitest.setup.ts",
];

pub fn is_test(path: &str) -> bool {
    let (folders, name) = super::super::split_path(path);
    let in_folder = folders
        .split('/')
        .any(|folder| FOLDERS.contains(&folder.to_lowercase().as_str()));
    if in_folder {
        return true;
    }
    let lower = name.to_lowercase();
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let lower_stem = stem.to_lowercase();
    NAMES.contains(&lower.as_str())
        || matches!(extension, "snap" | "bats")
        || (extension == "py" && lower.starts_with("test_"))
        || lower_stem
            .rsplit_once('.')
            .is_some_and(|(_, part)| PARTS.contains(&part))
        || ENDS.iter().any(|end| lower_stem.ends_with(end))
        || (CLASS_EXTENSIONS.contains(&extension)
            && CLASS_ENDS.iter().any(|end| stem.ends_with(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_are_known_by_folder_name_or_class() {
        for path in [
            "crates/web/tests/a.rs",
            "Tests/x",
            "a.test.ts",
            "a.stories.tsx",
            "pkg/a_test.go",
            "src/tests.rs",
            "test_a.py",
            "FooTest.java",
            "a.snap",
            "x/fixtures/data.json",
        ] {
            assert!(is_test(path), "{path}");
        }
        for path in [
            "",
            "tests",
            "src/latest.rs",
            "Latest.java",
            "contest.ts",
            "src/testing/a.rs",
            "attest_a.py",
            ".test",
            "é.rs",
        ] {
            assert!(!is_test(path), "{path}");
        }
    }
}
