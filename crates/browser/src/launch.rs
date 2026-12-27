//! Starting the browser and ending it.

use crate::cdp::{Cdp, CdpError, Event};
use rustycrew_platform::{
    group::{Console, Group},
    private,
};
use serde_json::json;
use std::{
    collections::VecDeque,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
    sync::mpsc,
};

/// Lets the browser run without its sandbox, where a container forbids it one. Read from the
/// environment of the server: nothing a page or an agent says can set it.
pub const SANDBOX_VARIABLE: &str = "RUSTYCREW_BROWSER_SANDBOX";
/// A cold disk is slow.
const START: Duration = Duration::from_secs(30);
/// How long it may take to write its profile once it is asked to end.
const END: Duration = Duration::from_secs(3);
const REMEMBERED_LINES: usize = 40;

/// Nothing in here comes from a page or an agent.
#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    /// The folder of its profile, made when missing.
    pub profile: PathBuf,
    /// A port of this machine that no page may reach: that of RustyCrew.
    pub closed_port: u16,
    pub sandbox: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("The folder of its profile could not be made: {0}")]
    Profile(io::Error),
    #[error("The browser could not be started: {0}")]
    Start(io::Error),
    #[error(
        "The browser cannot protect this machine from pages here: its sandbox is not available. \
         On Ubuntu and in containers the system has to allow it (unprivileged user namespaces). \
         If you accept the risk, start RustyCrew with {SANDBOX_VARIABLE}=0."
    )]
    Sandbox,
    #[error("The browser lacks a library of the system: {0}. Install it, or another browser.")]
    Library(String),
    #[error(
        "Another browser uses its profile, {0}. End that one, or the server of RustyCrew that \
         started it."
    )]
    InUse(String),
    #[error("The browser ended at once. It said: {0}")]
    Ended(String),
    #[error("The browser did not answer within {} seconds.", START.as_secs())]
    Late,
}

/// A browser that runs. Dropping it kills it.
pub struct Running {
    pub cdp: Cdp,
    /// Such as `Chrome/156.0.8078.159`.
    pub version: String,
    /// What it tells sites it is, without the word "headless".
    pub user_agent: String,
    group: Group,
    child: Child,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.group.kill();
    }
}

impl Running {
    /// Ends it, with time to write its profile, and everything it started.
    pub async fn stop(mut self) {
        self.cdp.tell(None, "Browser.close", json!({}));
        if tokio::time::timeout(END, self.child.wait()).await.is_err() {
            tracing::debug!("the browser had to be killed");
        }
    }

    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }
}

/// Starts the browser and waits until it answers.
pub async fn start(launch: &Launch) -> Result<(Running, mpsc::Receiver<Event>), LaunchError> {
    private::create_dir(&launch.profile).map_err(LaunchError::Profile)?;
    #[cfg(unix)]
    unlock(&launch.profile);
    let pipes = pipes::start(&launch.program, &arguments(launch))
        .await
        .map_err(LaunchError::Start)?;
    let pipes::Started {
        mut child,
        group,
        from,
        to,
    } = pipes;
    let said = Said::default();
    if let Some(errors) = child.stderr.take() {
        tokio::spawn(said.clone().listen(errors));
    }
    let (cdp, events) = Cdp::new(from, to);
    let mut running = Running {
        cdp,
        version: String::new(),
        user_agent: String::new(),
        group,
        child,
    };
    let version = running
        .cdp
        .call_within(START, None, "Browser.getVersion", json!({}))
        .await;
    let version = match version {
        Ok(version) => version,
        Err(CdpError::Late) => return Err(LaunchError::Late),
        Err(_) => {
            // Its last words may still be on their way.
            let _ = tokio::time::timeout(Duration::from_secs(1), running.child.wait()).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            return Err(explain(&said.text(), &launch.profile));
        }
    };
    let text = |key: &str| version[key].as_str().unwrap_or_default().to_owned();
    running.version = text("product").replace("Headless", "");
    running.user_agent = text("userAgent").replace("HeadlessChrome", "Chrome");
    Ok((running, events))
}

/// A browser that had no time to end leaves its lock, which names the computer. It takes one of
/// another computer for a browser that still runs there, and would never start again once a
/// container was made anew or the computer got another name. The profile belongs to this server
/// alone, so nobody runs there.
#[cfg(unix)]
fn unlock(profile: &Path) {
    let Ok(lock) = std::fs::read_link(profile.join("SingletonLock")) else {
        return;
    };
    let own = gethostname::gethostname();
    let lock = lock.to_string_lossy();
    // `name-of-the-host-1234`
    let host = lock.rsplit_once('-').map_or(&*lock, |(host, _)| host);
    if host == own.to_string_lossy() {
        // It sees by itself whether that process is still there.
        return;
    }
    tracing::info!(
        host,
        "the profile was locked under another name of this computer"
    );
    for name in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        let _ = std::fs::remove_file(profile.join(name));
    }
}

/// The browser keeps to itself: no window, no first steps, no sync, no updates, no sound, no
/// question about a permission.
fn arguments(launch: &Launch) -> Vec<OsString> {
    const FIXED: [&str; 28] = [
        "--headless=new",
        "--disable-gpu",
        "--hide-scrollbars",
        "--mute-audio",
        "--no-first-run",
        "--no-default-browser-check",
        "--no-service-autorun",
        "--disable-default-apps",
        "--disable-extensions",
        "--disable-sync",
        "--disable-breakpad",
        "--disable-component-update",
        "--disable-component-extensions-with-background-pages",
        "--disable-background-networking",
        // Without it the first page waits half a minute for a list from Google.
        "--disable-field-trial-config",
        "--disable-client-side-phishing-detection",
        "--disable-search-engine-choice-screen",
        "--disable-hang-monitor",
        // A page brought back whole would not say again where it and its frames came from.
        "--disable-back-forward-cache",
        "--disable-prompt-on-repost",
        // The last one: since version 154 a site without https would be an empty page that nobody
        // could accept.
        "--disable-features=OptimizationHints,MediaRouter,Translate,HttpsUpgrades,\
         GlobalMediaControls,HttpsFirstBalancedModeAutoEnable",
        "--metrics-recording-only",
        "--deny-permission-prompts",
        // The profile is in a private folder. A key ring would ask for a password.
        "--password-store=basic",
        "--use-mock-keychain",
        "--force-color-profile=srgb",
        "--edge-skip-compat-layer-relaunch",
        "--window-size=1280,800",
    ];
    let mut arguments: Vec<OsString> = FIXED.iter().map(Into::into).collect();
    let mut profile = OsString::from("--user-data-dir=");
    profile.push(&launch.profile);
    arguments.push(profile);
    let closed = format!(
        "--host-resolver-rules=MAP *:{} ~NOTFOUND",
        launch.closed_port
    );
    arguments.push(closed.into());
    if !launch.sandbox {
        arguments.push("--no-sandbox".into());
    }
    arguments
}

/// What the browser wrote last, for the message when it does not start.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<VecDeque<String>>>);

impl Said {
    /// Reads to the end: a full pipe would stop the browser.
    async fn listen(self, errors: impl AsyncRead + Unpin) {
        let mut lines = BufReader::new(errors).split(b'\n');
        while let Ok(Some(line)) = lines.next_segment().await {
            let line = String::from_utf8_lossy(&line);
            tracing::trace!("browser: {line}");
            let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if said.len() == REMEMBERED_LINES {
                said.pop_front();
            }
            said.push_back(line.chars().take(500).collect());
        }
    }

    fn text(&self) -> String {
        let said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        said.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

fn explain(said: &str, profile: &Path) -> LaunchError {
    let has = |words: &str| said.contains(words);
    if has("profile appears to be in use") || has("avoid profile corruption") {
        return LaunchError::InUse(profile.display().to_string());
    }
    if has("No usable sandbox") || has("without --no-sandbox") || has("setuid_sandbox_host") {
        return LaunchError::Sandbox;
    }
    let library = said.lines().find_map(|line| {
        let (_, rest) = line.split_once("error while loading shared libraries: ")?;
        Some(rest.split(':').next().unwrap_or(rest).to_owned())
    });
    if let Some(library) = library {
        return LaunchError::Library(library);
    }
    let last = said.lines().rfind(|line| !line.trim().is_empty());
    LaunchError::Ended(last.unwrap_or("nothing").trim().to_owned())
}

#[cfg(unix)]
mod pipes {
    use super::*;
    use std::ffi::OsStr;
    use tokio::process::{ChildStdin, ChildStdout};

    pub struct Started {
        pub child: Child,
        pub group: Group,
        pub from: ChildStdout,
        pub to: ChildStdin,
    }

    /// Where the tools of every system are.
    const SYSTEM: [&str; 3] = ["/usr/local/bin", "/usr/bin", "/bin"];

    /// What is installed as Google Chrome is a script that needs `readlink`, `dirname` and
    /// `cat`. A server started by the system may have been given a `PATH` without them.
    pub fn with_system(path: &OsStr) -> OsString {
        let mut folders: Vec<PathBuf> = std::env::split_paths(path)
            .filter(|folder| !folder.as_os_str().is_empty())
            .collect();
        for folder in SYSTEM.map(PathBuf::from) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        std::env::join_paths(folders).unwrap_or_else(|_| path.to_owned())
    }

    /// The browser reads commands from file 3 and answers in file 4. The shell moves the two
    /// pipes there and becomes the browser; program and arguments reach it as they are.
    pub async fn start(program: &Path, arguments: &[OsString]) -> io::Result<Started> {
        const MOVE: &str = r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#;
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", MOVE])
            .arg(program)
            .arg("--remote-debugging-pipe")
            .args(arguments)
            .env(
                "PATH",
                with_system(&std::env::var_os("PATH").unwrap_or_default()),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (mut child, group) = rustycrew_platform::group::spawn(&mut command, Console::Own)?;
        let missing = || io::Error::other("it has no pipes");
        Ok(Started {
            to: child.stdin.take().ok_or_else(missing)?,
            from: child.stdout.take().ok_or_else(missing)?,
            child,
            group,
        })
    }
}

#[cfg(windows)]
mod pipes {
    use super::*;
    use rustycrew_platform::pipe::{self, Lent};
    use tokio::net::windows::named_pipe::NamedPipeServer;

    pub struct Started {
        pub child: Child,
        pub group: Group,
        pub from: NamedPipeServer,
        pub to: NamedPipeServer,
    }

    /// The browser is told the numbers of the two ends it inherits.
    pub async fn start(program: &Path, arguments: &[OsString]) -> io::Result<Started> {
        let name = || format!("rustycrew-{}", uuid::Uuid::new_v4());
        let (to, reads) = pipe::to_child(&name()).await?;
        let (from, writes) = pipe::from_child(&name()).await?;
        let mut command = Command::new(program);
        command
            .arg("--remote-debugging-pipe")
            .arg(format!(
                "--remote-debugging-io-pipes={},{}",
                reads.number(),
                writes.number()
            ))
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (child, group) = Lent::during([&reads, &writes], || {
            rustycrew_platform::group::spawn(&mut command, Console::Own)
        })?;
        Ok(Started {
            child,
            group,
            from,
            to,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Launch {
        Launch {
            program: "/no/such/browser".into(),
            profile: tempfile::tempdir().unwrap().keep(),
            closed_port: 4400,
            sandbox: true,
        }
    }

    #[test]
    fn the_sandbox_is_only_left_out_when_asked_and_the_own_port_is_closed() {
        let on = arguments(&launch());
        assert!(!on.contains(&"--no-sandbox".into()));
        assert!(on.contains(&"--host-resolver-rules=MAP *:4400 ~NOTFOUND".into()));
        assert!(
            !on.iter()
                .any(|one| one.to_string_lossy().contains("remote-debugging-port"))
        );
        let off = arguments(&Launch {
            sandbox: false,
            ..launch()
        });
        assert!(off.contains(&"--no-sandbox".into()));
    }

    #[test]
    fn what_it_says_becomes_a_reason() {
        let explain = |said: &str| super::explain(said, Path::new("/data/browser"));
        let sandbox = explain("x\n[1:FATAL] No usable sandbox! If you are running on Ubuntu");
        assert!(matches!(sandbox, LaunchError::Sandbox));
        let library = explain(
            "/opt/chrome: error while loading shared libraries: libnss3.so: cannot open shared",
        );
        assert!(matches!(library, LaunchError::Library(name) if name == "libnss3.so"));
        let used = explain(
            "[1:ERROR] The profile appears to be in use by another Chromium process (57) on \
             another computer (old).\nError: Can't open display: \n",
        );
        assert!(used.to_string().contains("/data/browser"), "{used}");
        for (said, last) in [("", "nothing"), ("a\nb\n\n", "b")] {
            assert!(matches!(explain(said), LaunchError::Ended(text) if text == last));
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_a_lock_of_another_computer_is_removed() {
        use std::os::unix::fs::symlink;
        let own = gethostname::gethostname().to_string_lossy().into_owned();
        for (lock, stays) in [
            (format!("{own}-57"), true),
            (format!("x-{own}-57"), false),
            ("old-container-57".into(), false),
            ("odd".into(), false),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let names = ["SingletonLock", "SingletonSocket", "SingletonCookie"];
            for name in names {
                symlink(&lock, folder.path().join(name)).unwrap();
            }
            unlock(folder.path());
            for name in names {
                let is_there = folder.path().join(name).symlink_metadata().is_ok();
                assert_eq!(is_there, stays, "{name} for {lock}");
            }
            // Nothing to remove.
            unlock(&folder.path().join("none"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_tools_of_the_system_are_always_found() {
        for (path, all) in [
            ("", "/usr/local/bin:/usr/bin:/bin"),
            ("/own/bin", "/own/bin:/usr/local/bin:/usr/bin:/bin"),
            ("/bin::/own", "/bin:/own:/usr/local/bin:/usr/bin"),
            (
                "/usr/bin:/bin:/usr/local/bin",
                "/usr/bin:/bin:/usr/local/bin",
            ),
        ] {
            assert_eq!(pipes::with_system(path.as_ref()), all, "{path}");
        }
    }

    #[tokio::test]
    async fn a_program_that_is_not_there_is_said() {
        let Err(error) = start(&launch()).await else {
            panic!("it started")
        };
        let said = error.to_string();
        assert!(
            matches!(error, LaunchError::Ended(_) | LaunchError::Start(_)),
            "{said}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_program_that_ends_or_is_no_browser_is_said() {
        let Err(error) = start(&Launch {
            program: "/bin/ls".into(),
            ..launch()
        })
        .await
        else {
            panic!("it started")
        };
        assert!(matches!(error, LaunchError::Ended(_)), "{error}");
    }
}
