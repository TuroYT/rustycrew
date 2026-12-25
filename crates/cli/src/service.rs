//! `rustycrew service`: a user-level background service, never root.
//! systemd on Linux, launchd on macOS.

use crate::{
    client::Client,
    serve::{ServeArgs, log_folder},
};
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use std::{
    env, fmt, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{Duration, Instant},
};

const READY_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, Subcommand)]
pub enum ServiceCommand {
    /// Start the server now and at every login
    Install(InstallArgs),
    /// Stop the server and remove the service. Your data stays
    Uninstall(DryRun),
    /// Tell whether the service is installed and running
    Status,
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    #[command(flatten)]
    serve: ServeArgs,
    #[command(flatten)]
    dry_run: DryRun,
}

#[derive(Clone, Copy, Debug, Args)]
pub struct DryRun {
    /// Print the service file and the commands, and change nothing
    #[arg(long)]
    dry_run: bool,
}

/// How the service starts the server.
struct Launch {
    program: PathBuf,
    args: Vec<String>,
    /// Agents are found through it, and services start with a very short one.
    path: String,
    logs: PathBuf,
}

pub async fn run(command: ServiceCommand) -> anyhow::Result<ExitCode> {
    let manager = Manager::of_this_system()?;
    match command {
        ServiceCommand::Install(InstallArgs {
            serve: args,
            dry_run,
        }) => {
            let home = args.home.resolve()?;
            if dry_run.dry_run {
                let launch = launch(&args, &home)?;
                print!("{}", manager.describe_install(&launch));
                return Ok(ExitCode::SUCCESS);
            }
            if !manager.is_active() && Client::connect(&home).await?.is_some() {
                bail!("a server already runs on this data folder. Stop it first");
            }
            manager.install(&launch(&args, &home)?)?;
            wait_until_ready(&home).await?;
            println!("RustyCrew runs in the background and starts with your session.");
            println!("Logs are in {}.", log_folder(&home).display());
            println!("Run `rustycrew pair` to let a browser in.");
            if let Some(advice) = manager.advice() {
                println!("{advice}");
            }
        }
        ServiceCommand::Uninstall(DryRun { dry_run: true }) => {
            print!("{}", manager.describe_uninstall());
        }
        ServiceCommand::Uninstall(DryRun { dry_run: false }) => {
            if !manager.is_installed() {
                println!("The service is not installed.");
                return Ok(ExitCode::SUCCESS);
            }
            manager.uninstall()?;
            println!("The service is removed. Your data was kept.");
        }
        ServiceCommand::Status => {
            let text = match (manager.is_installed(), manager.is_active()) {
                (false, _) => "Not installed. Run `rustycrew service install`.",
                (true, true) => "Installed and running.",
                (true, false) => "Installed but not running.",
            };
            println!("{text}");
            if manager.is_installed() {
                println!("Defined in {}", manager.file.display());
            }
            if !manager.is_active() {
                return Ok(ExitCode::from(3));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Service managers report a program as started even if it stops right away.
async fn wait_until_ready(home: &Path) -> anyhow::Result<()> {
    let deadline = Instant::now() + READY_WITHIN;
    while Client::connect(home).await?.is_none() {
        if Instant::now() > deadline {
            bail!(
                "the service was installed but does not answer. Look in {}, or run \
                 `rustycrew serve` with the same options to see why",
                log_folder(home).display()
            );
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}

fn launch(args: &ServeArgs, home: &Path) -> anyhow::Result<Launch> {
    let utf8 = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .with_context(|| format!("{} is not valid UTF-8", path.display()))
    };
    let mut line = vec![
        "serve".into(),
        "--no-open".into(),
        "--home".into(),
        utf8(home)?,
        "--host".into(),
        args.host.to_string(),
        "--port".into(),
        args.port.to_string(),
    ];
    for host in &args.allow_host {
        line.extend(["--allow-host".into(), host.clone()]);
    }
    let program = env::current_exe().context("cannot find this program's own file")?;
    let path = env::var("PATH").context("PATH is not set")?;
    if path.contains(char::is_control) {
        bail!("PATH contains a line break, which a service cannot keep");
    }
    Ok(Launch {
        program,
        args: line,
        path,
        logs: log_folder(home),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Systemd,
    Launchd,
}

struct Manager {
    kind: Kind,
    /// Defines the service.
    file: PathBuf,
}

const UNIT: &str = "rustycrew.service";
const LABEL: &str = "dev.rustycrew.server";

impl Manager {
    fn of_this_system() -> anyhow::Result<Self> {
        let home = env::home_dir().context("cannot find your home folder")?;
        if cfg!(target_os = "macos") {
            return Ok(Self {
                kind: Kind::Launchd,
                file: home.join(format!("Library/LaunchAgents/{LABEL}.plist")),
            });
        }
        if cfg!(target_os = "linux") {
            let config = env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(".config"));
            return Ok(Self {
                kind: Kind::Systemd,
                file: config.join("systemd/user").join(UNIT),
            });
        }
        bail!(
            "background services are supported on Linux and macOS only. Run `rustycrew serve` \
             in a terminal, or start it with your own service manager"
        );
    }

    fn is_installed(&self) -> bool {
        self.file.exists()
    }

    fn is_active(&self) -> bool {
        match self.kind {
            Kind::Systemd => succeeds("systemctl", &["--user", "--quiet", "is-active", UNIT]),
            Kind::Launchd => launchd_target()
                .is_ok_and(|(_, service)| succeeds("launchctl", &["print", &service])),
        }
    }

    fn definition(&self, launch: &Launch) -> String {
        match self.kind {
            Kind::Systemd => systemd_unit(launch),
            Kind::Launchd => launchd_plist(launch),
        }
    }

    fn install(&self, launch: &Launch) -> anyhow::Result<()> {
        let write = || {
            fs::create_dir_all(self.file.parent().unwrap_or(Path::new("/")))?;
            fs::write(&self.file, self.definition(launch))
        };
        write().with_context(|| format!("cannot write {}", self.file.display()))?;
        self.install_commands()?.iter().try_for_each(Step::run)
    }

    fn install_commands(&self) -> anyhow::Result<Vec<Step>> {
        Ok(match self.kind {
            Kind::Systemd => vec![
                Step::new("systemctl", ["--user", "daemon-reload"]),
                Step::new("systemctl", ["--user", "enable", UNIT]),
                // Also picks up new options when it already runs.
                Step::new("systemctl", ["--user", "restart", UNIT]),
            ],
            Kind::Launchd => {
                let (domain, service) = launchd_target()?;
                let file = self.file.to_string_lossy();
                vec![
                    // Fails when it was not loaded, which is fine.
                    Step::new("launchctl", ["bootout", &service]).optional(),
                    Step::new("launchctl", ["bootstrap", &domain, &file]),
                ]
            }
        })
    }

    fn uninstall(&self) -> anyhow::Result<()> {
        let steps = self.uninstall_commands()?;
        // launchd refuses to stop a service that is not loaded.
        if self.kind == Kind::Systemd || self.is_active() {
            steps.iter().take(1).try_for_each(Step::run)?;
        }
        fs::remove_file(&self.file)
            .with_context(|| format!("cannot remove {}", self.file.display()))?;
        steps.iter().skip(1).try_for_each(Step::run)
    }

    fn uninstall_commands(&self) -> anyhow::Result<Vec<Step>> {
        Ok(match self.kind {
            Kind::Systemd => vec![
                Step::new("systemctl", ["--user", "disable", "--now", UNIT]),
                Step::new("systemctl", ["--user", "daemon-reload"]),
            ],
            Kind::Launchd => {
                let (_, service) = launchd_target()?;
                vec![Step::new("launchctl", ["bootout", &service])]
            }
        })
    }

    /// What `install` would write and run, for `--dry-run`.
    fn describe_install(&self, launch: &Launch) -> String {
        let mut text = format!(
            "Would write {}:\n\n{}\nThen would run:\n",
            self.file.display(),
            self.definition(launch)
        );
        match self.install_commands() {
            Ok(steps) => steps.iter().for_each(|step| text += &format!("  {step}\n")),
            Err(error) => text += &format!("  (unknown here: {error:#})\n"),
        }
        text
    }

    /// What `uninstall` would run and remove, for `--dry-run`.
    fn describe_uninstall(&self) -> String {
        let mut text = String::from("Would run:\n");
        match self.uninstall_commands() {
            Ok(steps) => steps.iter().for_each(|step| text += &format!("  {step}\n")),
            Err(error) => text += &format!("  (unknown here: {error:#})\n"),
        }
        text + &format!("Would remove {}.\n", self.file.display())
    }

    /// Without lingering, systemd ends user services at logout.
    fn advice(&self) -> Option<&'static str> {
        if self.kind != Kind::Systemd {
            return None;
        }
        let linger = Command::new("loginctl")
            .args(["show-user", "--property=Linger", "--value"])
            .arg(env::var_os("USER")?)
            .output()
            .ok()?;
        (linger.stdout.trim_ascii() == b"no").then_some(
            "It stops when you log out. To keep it running, use `loginctl enable-linger`.",
        )
    }
}

/// The domain of this user's graphical session, and the service in it.
fn launchd_target() -> anyhow::Result<(String, String)> {
    let output = Command::new("id").arg("-u").output()?;
    let id = String::from_utf8(output.stdout)?;
    let domain = format!("gui/{}", id.trim());
    let service = format!("{domain}/{LABEL}");
    Ok((domain, service))
}

fn succeeds(program: &str, args: &[&str]) -> bool {
    let output = Command::new(program).args(args).output();
    output.is_ok_and(|output| output.status.success())
}

/// A command of the service manager.
struct Step {
    program: &'static str,
    args: Vec<String>,
    /// Its failure is not an error.
    optional: bool,
}

impl Step {
    fn new<const N: usize>(program: &'static str, args: [&str; N]) -> Self {
        Self {
            program,
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            optional: false,
        }
    }

    fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    fn run(&self) -> anyhow::Result<()> {
        let output = Command::new(self.program)
            .args(&self.args)
            .output()
            .with_context(|| format!("cannot run {}. Is it installed?", self.program))?;
        if !output.status.success() && !self.optional {
            let reason = String::from_utf8_lossy(&output.stderr);
            bail!("`{self}` failed: {}", reason.trim());
        }
        Ok(())
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.program, self.args.join(" "))
    }
}

fn systemd_unit(launch: &Launch) -> String {
    let words: Vec<_> = std::iter::once(launch.program.to_string_lossy().as_ref())
        .chain(launch.args.iter().map(String::as_str))
        // `$` starts a variable in a command line only.
        .map(|word| systemd_quote(word).replace('$', "$$"))
        .collect();
    format!(
        "[Unit]\n\
         Description=RustyCrew, a crew of coding agents in your browser\n\
         \n\
         [Service]\n\
         ExecStart={}\n\
         Environment={}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         TimeoutStopSec=30\n\
         KillMode=mixed\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        words.join(" "),
        systemd_quote(&format!("PATH={}", launch.path)),
    )
}

fn systemd_quote(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

fn launchd_plist(launch: &Launch) -> String {
    let words: String = std::iter::once(launch.program.to_string_lossy().as_ref())
        .chain(launch.args.iter().map(String::as_str))
        .map(|word| format!("    <string>{}</string>\n", xml_escape(word)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20 <key>Label</key>\n\
         \x20 <string>{LABEL}</string>\n\
         \x20 <key>ProgramArguments</key>\n\
         \x20 <array>\n\
         {words}\
         \x20 </array>\n\
         \x20 <key>EnvironmentVariables</key>\n\
         \x20 <dict>\n\
         \x20   <key>PATH</key>\n\
         \x20   <string>{}</string>\n\
         \x20 </dict>\n\
         \x20 <key>RunAtLoad</key>\n\
         \x20 <true/>\n\
         \x20 <key>KeepAlive</key>\n\
         \x20 <dict>\n\
         \x20   <key>SuccessfulExit</key>\n\
         \x20   <false/>\n\
         \x20 </dict>\n\
         \x20 <key>ExitTimeOut</key>\n\
         \x20 <integer>30</integer>\n\
         \x20 <key>StandardErrorPath</key>\n\
         \x20 <string>{}/launchd.log</string>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(&launch.path),
        xml_escape(&launch.logs.to_string_lossy()),
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn odd() -> Launch {
        Launch {
            program: "/opt/a b/rusty\"crew".into(),
            args: vec!["serve".into(), "--home".into(), "/x/50% $HOME\\é".into()],
            path: "/usr/bin:/a&b <c>".into(),
            logs: "/x/logs".into(),
        }
    }

    #[test]
    fn units_quote_every_special_character() {
        let unit = systemd_unit(&odd());
        assert!(
            unit.contains(
                "ExecStart=\"/opt/a b/rusty\\\"crew\" \"serve\" \"--home\" \"/x/50%% $$HOME\\\\é\"\n"
            ),
            "{unit}"
        );
        assert!(unit.contains("Environment=\"PATH=/usr/bin:/a&b <c>\"\n"));
        assert!(unit.lines().all(|line| !line.starts_with(' ')));
    }

    fn manager(kind: Kind) -> Manager {
        Manager {
            kind,
            file: "/x/service-file".into(),
        }
    }

    #[test]
    fn a_dry_run_names_the_file_and_every_command() {
        let text = manager(Kind::Systemd).describe_install(&odd());
        assert!(
            text.starts_with("Would write /x/service-file:\n\n[Unit]\n"),
            "{text}"
        );
        for command in [
            "daemon-reload",
            "enable rustycrew.service",
            "restart rustycrew.service",
        ] {
            assert!(
                text.contains(&format!("  systemctl --user {command}\n")),
                "{text}"
            );
        }
        let text = manager(Kind::Systemd).describe_uninstall();
        assert_eq!(
            text,
            "Would run:\n  systemctl --user disable --now rustycrew.service\n  \
             systemctl --user daemon-reload\nWould remove /x/service-file.\n"
        );
    }

    #[test]
    fn a_failing_command_is_an_error_unless_it_is_optional() {
        let fails = || Step::new("sh", ["-c", "echo nope >&2; exit 3"]);
        let error = fails().run().unwrap_err().to_string();
        assert!(
            error.contains("`sh -c echo nope >&2; exit 3` failed: nope"),
            "{error}"
        );
        fails().optional().run().unwrap();
        let missing = Step::new("rustycrew-no-such-program", [])
            .run()
            .unwrap_err();
        assert!(
            missing
                .to_string()
                .contains("cannot run rustycrew-no-such-program")
        );
    }

    #[test]
    fn property_lists_escape_every_special_character() {
        let plist = launchd_plist(&odd());
        assert!(plist.contains("<string>/usr/bin:/a&amp;b &lt;c&gt;</string>"));
        assert!(plist.contains("    <string>/x/50% $HOME\\é</string>\n"));
        assert!(plist.contains("  <key>Label</key>\n"));
        assert!(plist.contains("<string>/x/logs/launchd.log</string>"));
    }
}
