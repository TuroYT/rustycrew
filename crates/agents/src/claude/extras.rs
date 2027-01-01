//! What a person can turn on for every start of Claude Code: its browser, and Code Mode. And what
//! it can start without: MCP servers and skills.

use crate::{
    ClaudeExtras, Launch,
    tooling::{Tooling, merge},
};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Without a terminal, Claude Code only takes its `1` from `--settings`. A `0` in the
/// environment or in the user's own settings wins over that.
const CODE_MODE: &str = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE";
const EXTENSION: &str = "fcoeoabgfenejglbffodgkkbkcdhcgfn";
/// The system may ask the user before it lets a program look into the folder of a browser.
const LOOK_LIMIT: Duration = Duration::from_secs(1);

/// Whether the switch has a say: the arguments of the user win.
fn connects_browser(extras: ClaudeExtras, own: &[String]) -> bool {
    extras.chrome && !own.iter().any(|arg| arg == "--no-chrome")
}

/// Puts the extras into the arguments of the driver, the settings it passes and the launch
/// of the user.
pub(super) fn apply(
    extras: ClaudeExtras,
    launch: &mut Launch,
    args: &mut Vec<String>,
    settings: &mut Map<String, Value>,
) {
    if connects_browser(extras, &launch.args) && !launch.args.iter().any(|arg| arg == "--chrome") {
        args.push("--chrome".to_owned());
    }
    if !extras.code_mode {
        return;
    }
    // Replaces a `0` of this entry and one that the server was started with.
    let is_same =
        |name: &str| name == CODE_MODE || (cfg!(windows) && name.eq_ignore_ascii_case(CODE_MODE));
    launch.env.retain(|name, _| !is_same(name));
    launch.env.insert(CODE_MODE.to_owned(), "1".to_owned());
    match OwnSettings::of(&launch.args) {
        OwnSettings::None => turn_on(settings),
        OwnSettings::Text(at, mut own) => {
            turn_on(&mut own);
            write_out(&mut launch.args[at], own);
        }
        OwnSettings::File => {}
    }
}

/// Names the servers and skills to start without, in the one `--settings` that counts.
pub(super) fn leave_out(tools: &Tooling, launch: &mut Launch, settings: &mut Map<String, Value>) {
    let off = tools.claude_settings();
    if off.is_empty() {
        return;
    }
    match OwnSettings::of(&launch.args) {
        OwnSettings::None => merge(settings, off),
        OwnSettings::Text(at, mut own) => {
            merge(&mut own, off);
            write_out(&mut launch.args[at], own);
        }
        OwnSettings::File => {}
    }
}

fn write_out(arg: &mut String, settings: Map<String, Value>) {
    let flag = match arg.starts_with("--settings=") {
        true => "--settings=",
        false => "",
    };
    *arg = format!("{flag}{}", Value::Object(settings));
}

fn turn_on(settings: &mut Map<String, Value>) {
    let env = settings.entry("env").or_insert_with(|| json!({}));
    if !env.is_object() {
        *env = json!({});
    }
    env[CODE_MODE] = "1".into();
}

/// The `--settings` among the arguments of the user. Claude Code takes the last one only.
enum OwnSettings {
    None,
    /// Written out, in the argument at this place.
    Text(usize, Map<String, Value>),
    /// A file, whose content must not end up on a command line that other users can read.
    File,
}

impl OwnSettings {
    fn of(args: &[String]) -> Self {
        let mut found = Self::None;
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            let value = match arg.strip_prefix("--settings") {
                Some("") => {
                    at += 1;
                    args.get(at).map(String::as_str)
                }
                Some(rest) => rest.strip_prefix('='),
                None => None,
            };
            if let Some(value) = value {
                found = match serde_json::from_str(value) {
                    Ok(Value::Object(own)) => Self::Text(at, own),
                    _ => Self::File,
                };
            }
            at += 1;
        }
        found
    }
}

/// What keeps an extra from working and is known before the start.
pub(super) fn obstacles(extras: ClaudeExtras, tools: &Tooling, own: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    if extras.chrome && !connects_browser(extras, own) {
        found.push(
            "Claude in Chrome is turned on, but the arguments of this provider have --no-chrome, which wins."
                .to_owned(),
        );
    }
    if extras.code_mode && matches!(OwnSettings::of(own), OwnSettings::File) {
        found.push(format!(
            "Code Mode is turned on, but the arguments of this provider name a settings file, and Claude Code takes only one. Add \"{CODE_MODE}\": \"1\" to the \"env\" block of that file."
        ));
    }
    if !tools.claude_settings().is_empty() && matches!(OwnSettings::of(own), OwnSettings::File) {
        found.push("The MCP servers and skills that you turned off stay on: the arguments of this provider name a settings file, and Claude Code takes only one.".to_owned());
    }
    found
}

/// The browser that a conversation expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Browser {
    has_extension: bool,
}

impl Browser {
    /// `None` when it is not asked for.
    pub async fn expected(extras: ClaudeExtras, own: &[String]) -> Option<Self> {
        if !connects_browser(extras, own) {
            return None;
        }
        let look = tokio::task::spawn_blocking(|| {
            let folders = std::env::home_dir().map(|home| {
                let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
                browser_folders(std::env::consts::OS, &home, named)
            });
            folders.is_some_and(|folders| folders.iter().any(|folder| has_extension(folder)))
        });
        // Without an answer there is nothing to warn about.
        let found = tokio::time::timeout(LOOK_LIMIT, look).await;
        let has_extension = found.map_or(true, |found| found.unwrap_or(true));
        Some(Self { has_extension })
    }

    /// Why Claude cannot use it, from what Claude Code says when it starts.
    pub fn problem(self, init: &Value) -> Option<String> {
        let mut servers = init["mcp_servers"].as_array().into_iter().flatten();
        let server = servers.find(|server| server["name"] == "claude-in-chrome");
        let is_there = server.is_some_and(|server| {
            !matches!(server["status"].as_str(), Some("failed" | "disabled"))
        });
        if !is_there {
            return Some("Claude in Chrome is turned on, but Claude Code started without it. It needs a sign-in with a Claude plan (not an API key or another provider), it does not work inside WSL, Claude Code may leave it out in Code Mode, and an organization can turn it off.".to_owned());
        }
        (!self.has_extension).then(|| {
            format!("Claude in Chrome is turned on, but its extension was not found in a browser of the computer that runs RustyCrew. Install it from https://chromewebstore.google.com/detail/claude/{EXTENSION}, sign in to it with the account that Claude Code uses, and keep the browser open.")
        })
    }
}

/// Where the browsers that Claude Code connects to keep their profiles.
fn browser_folders(
    system: &str,
    home: &Path,
    named: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let under = |root: PathBuf, names: &[&str]| -> Vec<PathBuf> {
        names.iter().map(|name| root.join(name)).collect()
    };
    match system {
        "macos" => under(
            home.join("Library/Application Support"),
            &[
                "Google/Chrome",
                "Google/Chrome Beta",
                "Google/Chrome Canary",
                "Chromium",
                "Microsoft Edge",
                "BraveSoftware/Brave-Browser",
                "Arc/User Data",
                "Vivaldi",
                "com.operasoftware.Opera",
            ],
        ),
        "windows" => {
            let local = named("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local"));
            let roaming = named("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming"));
            let mut folders = under(
                local,
                &[
                    "Google/Chrome/User Data",
                    "Google/Chrome Beta/User Data",
                    "Google/Chrome SxS/User Data",
                    "Chromium/User Data",
                    "Microsoft/Edge/User Data",
                    "BraveSoftware/Brave-Browser/User Data",
                    "Vivaldi/User Data",
                ],
            );
            folders.push(roaming.join("Opera Software/Opera Stable"));
            folders
        }
        _ => {
            let config = named("XDG_CONFIG_HOME").filter(|path| path.is_absolute());
            under(
                config.unwrap_or_else(|| home.join(".config")),
                &[
                    "google-chrome",
                    "google-chrome-beta",
                    "google-chrome-unstable",
                    "chromium",
                    "microsoft-edge",
                    "BraveSoftware/Brave-Browser",
                    "vivaldi",
                    "opera",
                ],
            )
        }
    }
}

/// Whether a profile of this browser has the extension of Claude.
fn has_extension(browser: &Path) -> bool {
    let is_in = |profile: &Path| profile.join("Extensions").join(EXTENSION).is_dir();
    // Opera keeps its only profile in the folder itself.
    if is_in(browser) {
        return true;
    }
    let profiles = std::fs::read_dir(browser).into_iter().flatten().flatten();
    profiles
        .filter(|entry| {
            let name = entry.file_name();
            name == "Default" || name.to_string_lossy().starts_with("Profile ")
        })
        .any(|entry| is_in(&entry.path()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::Driver;

    const BOTH: ClaudeExtras = ClaudeExtras {
        chrome: true,
        code_mode: true,
    };
    const CHROME: ClaudeExtras = ClaudeExtras {
        chrome: true,
        code_mode: false,
    };
    const SCRIPTS: ClaudeExtras = ClaudeExtras {
        chrome: false,
        code_mode: true,
    };

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// The launch of the user, the arguments of the driver and its settings.
    fn applied(extras: ClaudeExtras, own: &[&str]) -> (Launch, Vec<String>, Value) {
        let mut launch = Launch {
            driver: Driver::Claude,
            command: "claude".into(),
            args: words(own),
            env: [(CODE_MODE.to_owned(), "0".to_owned())].into(),
        };
        let (mut args, mut settings) = (words(&["-p"]), Map::new());
        settings.insert("fastMode".into(), true.into());
        apply(extras, &mut launch, &mut args, &mut settings);
        (launch, args, settings.into())
    }

    #[test]
    fn nothing_changes_while_both_are_off() {
        let (launch, args, settings) = applied(ClaudeExtras::default(), &["--verbose"]);
        assert_eq!((launch.args, args), (words(&["--verbose"]), words(&["-p"])));
        assert_eq!(launch.env[CODE_MODE], "0");
        assert_eq!(settings, json!({ "fastMode": true }));
        assert!(
            obstacles(
                ClaudeExtras::default(),
                &Tooling::default(),
                &words(&["--settings", "f"])
            )
            .is_empty()
        );
    }

    #[test]
    fn the_browser_is_a_flag_unless_the_user_chose() {
        assert_eq!(applied(CHROME, &[]).1, ["-p", "--chrome"]);
        for own in ["--chrome", "--no-chrome"] {
            assert_eq!(applied(CHROME, &[own]).1, ["-p"], "{own}");
        }
        assert!(obstacles(CHROME, &Tooling::default(), &words(&["--chrome"])).is_empty());
        let told = obstacles(CHROME, &Tooling::default(), &words(&["--no-chrome"]));
        assert!(told.len() == 1 && told[0].contains("--no-chrome"));
        // Chrome alone has no part in the settings.
        assert_eq!(applied(CHROME, &[]).2, json!({ "fastMode": true }));
        assert_eq!(applied(CHROME, &[]).0.env[CODE_MODE], "0");
    }

    #[test]
    fn code_mode_goes_into_the_settings_and_replaces_an_off_of_this_entry() {
        let (launch, args, settings) = applied(SCRIPTS, &[]);
        assert_eq!(args, ["-p"]);
        assert_eq!(launch.env[CODE_MODE], "1");
        assert_eq!(
            settings,
            json!({ "fastMode": true, "env": { CODE_MODE: "1" } })
        );
        assert_eq!(applied(BOTH, &[]).1, ["-p", "--chrome"]);
    }

    #[test]
    fn code_mode_joins_the_settings_that_the_user_wrote_out() {
        let on = json!({ "env": { "A": "é", CODE_MODE: "1" } });
        let own = r#"{"env":{"A":"é"}}"#;
        let (launch, _, settings) = applied(SCRIPTS, &["--settings", own, "--verbose"]);
        assert_eq!(launch.args[0], "--settings");
        assert_eq!(serde_json::from_str::<Value>(&launch.args[1]).unwrap(), on);
        assert_eq!(launch.args[2], "--verbose");
        assert_eq!(settings, json!({ "fastMode": true }));

        let (launch, ..) = applied(SCRIPTS, &[&format!("--settings={own}")]);
        let text = launch.args[0].strip_prefix("--settings=").unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), on);

        // The last one counts, whatever its env block is.
        let (launch, ..) = applied(
            SCRIPTS,
            &["--settings", "f.json", "--settings", r#"{"env":1}"#],
        );
        assert_eq!(launch.args[1], "f.json");
        assert_eq!(
            serde_json::from_str::<Value>(&launch.args[3]).unwrap(),
            json!({ "env": { CODE_MODE: "1" } })
        );
    }

    #[test]
    fn a_settings_file_is_left_alone_and_the_user_is_told() {
        for own in [
            &["--settings", "f.json"][..],
            &["--settings=f.json"],
            &["--settings={broken"],
            &["--settings", "[]"],
        ] {
            assert_eq!(applied(SCRIPTS, own).0.args, own);
            let told = obstacles(SCRIPTS, &Tooling::default(), &words(own));
            assert!(told.len() == 1 && told[0].contains(CODE_MODE), "{own:?}");
            assert!(obstacles(CHROME, &Tooling::default(), &words(own)).is_empty());
        }
        for own in [&["--settings"][..], &["--settings-x", "f"], &["settings"]] {
            assert!(
                obstacles(SCRIPTS, &Tooling::default(), &words(own)).is_empty(),
                "{own:?}"
            );
        }
    }

    #[test]
    fn what_is_turned_off_joins_the_settings_that_count() {
        let tools = Tooling {
            servers_off: vec!["old".into()],
            skills_off: vec!["review".into()],
            ..Tooling::default()
        };
        let left = |own: &[&str]| {
            let (mut launch, _, _) = applied(ClaudeExtras::default(), own);
            let mut settings = Map::new();
            leave_out(&tools, &mut launch, &mut settings);
            (launch.args, Value::Object(settings))
        };
        let off = json!({
            "deniedMcpServers": [{ "serverName": "old" }], "skillOverrides": { "review": "off" },
        });
        assert_eq!(left(&[]), (Vec::new(), off));
        let (args, settings) = left(&[r#"--settings={"skillOverrides":{"x":"off"}}"#]);
        assert_eq!(settings, json!({}));
        let own = args[0].strip_prefix("--settings=").unwrap();
        let own: Value = serde_json::from_str(own).unwrap();
        assert_eq!(
            own["skillOverrides"],
            json!({ "x": "off", "review": "off" })
        );
        assert_eq!(own["deniedMcpServers"][0]["serverName"], "old");

        assert_eq!(left(&["--settings", "f.json"]).0, ["--settings", "f.json"]);
        let none = ClaudeExtras::default();
        let told = obstacles(none, &tools, &words(&["--settings", "f.json"]));
        assert!(told.len() == 1 && told[0].contains("stay on"), "{told:?}");
        assert!(obstacles(none, &tools, &[]).is_empty());
    }

    #[test]
    fn a_missing_browser_is_explained() {
        let init = |servers: Value| json!({ "mcp_servers": servers });
        let there = |status: &str| init(json!([{ "name": "claude-in-chrome", "status": status }]));
        let (with, without) = (
            Browser {
                has_extension: true,
            },
            Browser {
                has_extension: false,
            },
        );
        for status in ["connected", "pending"] {
            assert_eq!(with.problem(&there(status)), None);
            let told = without.problem(&there(status)).unwrap();
            assert!(told.contains("chromewebstore.google.com"), "{told}");
        }
        for frame in [
            json!({}),
            init(json!([])),
            init(json!([{ "name": "other", "status": "connected" }])),
            there("failed"),
            there("disabled"),
        ] {
            for browser in [with, without] {
                let told = browser.problem(&frame).unwrap();
                assert!(told.contains("Claude plan"), "{told}");
            }
        }
    }

    #[test]
    fn the_extension_is_looked_for_in_every_profile() {
        let home = tempfile::tempdir().unwrap();
        let browser = home.path().join("google-chrome");
        assert!(!has_extension(&browser), "no browser at all");
        let put = |profile: &str| {
            let place = browser.join(profile).join("Extensions").join(EXTENSION);
            std::fs::create_dir_all(&place).unwrap();
            place
        };
        // Left behind by an extension that was removed, or not a profile.
        put("Guest Profile");
        std::fs::create_dir_all(browser.join("Default/Extensions")).unwrap();
        assert!(!has_extension(&browser));
        for profile in ["Default", "Profile 12", ""] {
            let place = put(profile);
            assert!(has_extension(&browser), "{profile}");
            std::fs::remove_dir(place).unwrap();
            assert!(!has_extension(&browser), "{profile}");
        }
    }

    #[test]
    fn browsers_are_where_each_system_puts_them() {
        let home = Path::new("/home/ada");
        let none = |_: &str| None;
        assert!(browser_folders("linux", home, none).contains(&home.join(".config/google-chrome")));
        let relative = |_: &str| Some(PathBuf::from("here"));
        assert!(browser_folders("linux", home, relative)[0].starts_with(home));
        let mac = browser_folders("macos", home, none);
        assert!(mac.contains(&home.join("Library/Application Support/Google/Chrome")));
        let named = |name: &str| (name == "LOCALAPPDATA").then(|| home.join("local"));
        let windows = browser_folders("windows", home, named);
        assert!(windows.contains(&home.join("local/Google/Chrome/User Data")));
        assert!(windows.contains(&home.join("AppData/Roaming/Opera Software/Opera Stable")));
    }
}
