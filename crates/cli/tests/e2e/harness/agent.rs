//! The scripted agent, registered under both protocols the tests need.

use super::Agents;
use rustycrew_proto::{AgentSettings, Driver};
use std::{
    env::consts::EXE_SUFFIX,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::SystemTime,
};

/// Speaks the Agent Client Protocol: no steering, no questions.
pub const ACP: &str = "fake";
/// Speaks the protocol of Claude Code, which has both.
pub const CLAUDE: &str = "fake-claude";

pub fn settings(home: &Path) -> Agents {
    let agent = |name: &str, driver, args: &[&str]| AgentSettings {
        name: name.into(),
        driver: Some(driver),
        command: program().to_str().unwrap().into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        env: [
            ("RUSTYCREW_FAKE_HOME", home.to_str().unwrap()),
            ("RUSTYCREW_FAKE_PIDS", home.join("pids").to_str().unwrap()),
            ("RUSTYCREW_FAKE_SPEED", "1000"),
            ("RUSTYCREW_FAKE_ACP", "usage"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into(),
        ..AgentSettings::default()
    };
    [
        (ACP.into(), agent("Fake", Driver::Acp, &["acp"])),
        (CLAUDE.into(), agent("Fake Claude", Driver::Claude, &[])),
    ]
    .into()
}

/// Built when it is missing or older than its sources: Cargo only builds the programs of
/// the package under test.
pub fn program() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let ours = Path::new(env!("CARGO_BIN_EXE_rustycrew"));
        let program = ours.with_file_name(format!("rustycrew-fake-agent{EXE_SUFFIX}"));
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fake-agent/src");
        if modified(&program) <= newest(&sources) {
            let target = ours.parent().and_then(Path::parent).unwrap();
            let mut build = Command::new(env!("CARGO"));
            build.args(["build", "-p", "rustycrew-fake-agent", "--target-dir"]);
            assert!(build.arg(target).status().unwrap().success());
        }
        program
    })
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|meta| meta.modified()).ok()
}

fn newest(folder: &Path) -> Option<SystemTime> {
    let entries = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let times = entries.map(|path| match path.is_dir() {
        true => newest(&path),
        false => modified(&path),
    });
    times.max().flatten()
}
