//! `rustycrew service`: a user-level background service, never root.
//! systemd on Linux, launchd on macOS, the Task Scheduler on Windows.

use crate::{
    client::Client,
    serve::{ServeArgs, log_folder},
};
use anyhow::{Context, bail};
use clap::{Args, Parser, Subcommand};
use rustycrew_platform::{program, stop};
use rustycrew_server::config::{HomeLock, Running};
use std::{
    env, fmt, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{Duration, Instant},
};

const READY_WITHIN: Duration = Duration::from_secs(20);
/// The server gives its agents 15 seconds.
const STOPPED_WITHIN: Duration = Duration::from_secs(25);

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
    /// Agents are found through it, and services start with a very short one. Windows gives
    /// a task the one of the user.
    path: String,
    home: PathBuf,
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
            install(&manager, &args, &home).await?;
            println!("Run `rustycrew pair` to let a browser in.");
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

async fn install(manager: &Manager, args: &ServeArgs, home: &Path) -> anyhow::Result<()> {
    manager.install(&launch(args, home)?)?;
    wait_until_ready(home).await?;
    println!("RustyCrew runs in the background and starts with your session.");
    println!("Logs are in {}.", log_folder(home).display());
    if let Some(advice) = manager.advice() {
        println!("{advice}");
    }
    Ok(())
}

/// As `rustycrew service install` does without options.
pub async fn install_default(home: &Path) -> anyhow::Result<()> {
    #[derive(Parser)]
    struct Defaults {
        #[command(flatten)]
        serve: ServeArgs,
    }
    let args = Defaults::try_parse_from(["rustycrew"])?.serve;
    install(&Manager::of_this_system()?, &args, home).await
}

/// False also where there is no service manager.
pub fn is_installed() -> bool {
    Manager::of_this_system().is_ok_and(|manager| manager.is_installed())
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
        home: home.to_owned(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Systemd,
    Launchd,
    Scheduler,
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
        if cfg!(windows) {
            let data = env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join("AppData").join("Local"));
            return Ok(Self {
                kind: Kind::Scheduler,
                file: data.join("rustycrew-service.xml"),
            });
        }
        bail!(
            "background services need systemd, launchd or the Windows Task Scheduler. Run \
             `rustycrew serve` in a terminal, or start it with your own service manager"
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
            Kind::Scheduler => scheduled_task_runs(),
        }
    }

    fn definition(&self, launch: &Launch) -> String {
        match self.kind {
            Kind::Systemd => systemd_unit(launch),
            Kind::Launchd => launchd_plist(launch),
            Kind::Scheduler => scheduled_task(launch),
        }
    }

    fn install(&self, launch: &Launch) -> anyhow::Result<()> {
        let write = || {
            fs::create_dir_all(self.file.parent().unwrap_or(Path::new("/")))?;
            let definition = self.definition(launch);
            match self.kind {
                Kind::Scheduler => fs::write(&self.file, utf16(&definition)),
                Kind::Systemd | Kind::Launchd => fs::write(&self.file, definition),
            }
        };
        write().with_context(|| format!("cannot write {}", self.file.display()))?;
        self.install_commands(launch)?
            .iter()
            .try_for_each(Step::run)
    }

    fn install_commands(&self, launch: &Launch) -> anyhow::Result<Vec<Step>> {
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
            Kind::Scheduler => {
                let task = task_name();
                let file = self.file.to_string_lossy();
                let mut steps = stop_task(&launch.home);
                steps.extend([
                    schtasks(["/Create", "/TN", &task, "/XML", &file, "/F"]),
                    schtasks(["/Run", "/TN", &task]),
                ]);
                steps
            }
        })
    }

    fn uninstall(&self) -> anyhow::Result<()> {
        let steps = self.uninstall_commands()?;
        // systemd reads its files again once ours is gone.
        let (before, after) = match self.kind {
            Kind::Systemd => steps.split_at(1),
            Kind::Launchd | Kind::Scheduler => steps.split_at(steps.len()),
        };
        // launchd refuses to stop a service that is not loaded.
        if self.kind != Kind::Launchd || self.is_active() {
            before.iter().try_for_each(Step::run)?;
        }
        fs::remove_file(&self.file)
            .with_context(|| format!("cannot remove {}", self.file.display()))?;
        after.iter().try_for_each(Step::run)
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
            Kind::Scheduler => {
                let mut steps = match self.home_of_task() {
                    Some(home) => stop_task(&home),
                    None => Vec::new(),
                };
                // Somebody may have removed the task in the Task Scheduler.
                steps.push(schtasks(["/Delete", "/TN", &task_name(), "/F"]).optional());
                steps
            }
        })
    }

    /// The data folder that the installed task uses.
    fn home_of_task(&self) -> Option<PathBuf> {
        home_in_task(&from_utf16(&fs::read(&self.file).ok()?)?)
    }

    /// What `install` would write and run, for `--dry-run`.
    fn describe_install(&self, launch: &Launch) -> String {
        let mut text = format!(
            "Would write {}:\n\n{}\nThen would run:\n",
            self.file.display(),
            self.definition(launch)
        );
        match self.install_commands(launch) {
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

/// One thing to do, in order.
struct Step {
    what: What,
    /// Its failure is not an error.
    optional: bool,
}

enum What {
    /// A command of the service manager.
    Run { program: String, args: Vec<String> },
    /// The server on this data folder ends by itself, with its agents, if there is one.
    StopServer { home: PathBuf },
}

impl Step {
    fn new<const N: usize>(program: impl Into<String>, args: [&str; N]) -> Self {
        Self {
            what: What::Run {
                program: program.into(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            },
            optional: false,
        }
    }

    fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    fn run(&self) -> anyhow::Result<()> {
        let (program, args) = match &self.what {
            What::Run { program, args } => (program, args),
            What::StopServer { home } => return stop_server(home),
        };
        let output = Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("cannot run {program}. Is it installed?"))?;
        if !output.status.success() && !self.optional {
            let reason = String::from_utf8_lossy(&output.stderr);
            bail!("`{self}` failed: {}", reason.trim());
        }
        Ok(())
    }
}

fn stop_server(home: &Path) -> anyhow::Result<()> {
    let is_free = || HomeLock::acquire(home).is_ok();
    let Some(running) = Running::read(home).filter(|_| !is_free()) else {
        return Ok(());
    };
    // One that does not listen any more is ended by the step that follows.
    if stop::ask(running.pid).is_err() {
        return Ok(());
    }
    let deadline = Instant::now() + STOPPED_WITHIN;
    while !is_free() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.what {
            What::Run { program, args } => {
                write!(f, "{program}")?;
                args.iter().try_for_each(|arg| match arg.contains(' ') {
                    true => write!(f, " \"{arg}\""),
                    false => write!(f, " {arg}"),
                })
            }
            What::StopServer { home } => {
                write!(f, "(ask the server on {} to stop)", home.display())
            }
        }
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
        xml_escape(&log_folder(&launch.home).to_string_lossy()),
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn schtasks<const N: usize>(args: [&str; N]) -> Step {
    Step::new(program::system("schtasks.exe").to_string_lossy(), args)
}

/// Every user of the machine has a task of their own, and all tasks share one folder.
fn task_name() -> String {
    format!("RustyCrew {}", user().replace('\\', " "))
}

fn user() -> String {
    let name = env::var("USERNAME").unwrap_or_default();
    match env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{name}"),
        _ => name,
    }
}

/// Stops the task, and keeps it from starting the server again meanwhile. All of it fails
/// when there is no task yet or it does not run, which is fine.
fn stop_task(home: &Path) -> Vec<Step> {
    let task = task_name();
    vec![
        schtasks(["/Change", "/TN", &task, "/DISABLE"]).optional(),
        Step {
            what: What::StopServer { home: home.into() },
            optional: false,
        },
        schtasks(["/End", "/TN", &task]).optional(),
    ]
}

/// Asks the scheduler for the state of the task. `schtasks` has it only in the language of the
/// user, and its "last result" is of no use: each minute, the start that is skipped because the
/// server runs already takes the place of "it runs".
fn scheduled_task_runs() -> bool {
    /// `TASK_STATE_RUNNING`.
    const RUNNING: &str = "4";
    /// The name of the task comes in a variable, so that nothing in it is taken for code.
    const ASK: &str = "$ErrorActionPreference = 'Stop'; \
        $tasks = New-Object -ComObject Schedule.Service; $tasks.Connect(); \
        [int]$tasks.GetFolder('\\').GetTask($env:RUSTYCREW_TASK).State";
    let output = Command::new(program::system(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", ASK])
        .env("RUSTYCREW_TASK", task_name())
        .output();
    output.is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == RUNNING)
}

/// It runs at logon, and is tried every minute: the scheduler has nothing else to start a
/// server again that crashed, and does nothing while one runs. `conhost --headless` gives
/// the server a console without a window. Tasks have a low priority and an end otherwise.
fn scheduled_task(launch: &Launch) -> String {
    let words: String = std::iter::once(launch.program.to_string_lossy().as_ref())
        .chain(launch.args.iter().map(String::as_str))
        .map(|word| format!(" {}", windows_quote(word)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n\
         \x20 <RegistrationInfo>\n\
         \x20   <Description>RustyCrew, a crew of coding agents in your browser</Description>\n\
         \x20   <Documentation>{home}</Documentation>\n\
         \x20 </RegistrationInfo>\n\
         \x20 <Triggers>\n\
         \x20   <LogonTrigger>\n\
         \x20     <Enabled>true</Enabled>\n\
         \x20     <UserId>{user}</UserId>\n\
         \x20   </LogonTrigger>\n\
         \x20   <TimeTrigger>\n\
         \x20     <Repetition>\n\
         \x20       <Interval>PT1M</Interval>\n\
         \x20     </Repetition>\n\
         \x20     <StartBoundary>2020-01-01T00:00:00</StartBoundary>\n\
         \x20     <Enabled>true</Enabled>\n\
         \x20   </TimeTrigger>\n\
         \x20 </Triggers>\n\
         \x20 <Principals>\n\
         \x20   <Principal id=\"Author\">\n\
         \x20     <UserId>{user}</UserId>\n\
         \x20     <LogonType>InteractiveToken</LogonType>\n\
         \x20     <RunLevel>LeastPrivilege</RunLevel>\n\
         \x20   </Principal>\n\
         \x20 </Principals>\n\
         \x20 <Settings>\n\
         \x20   <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n\
         \x20   <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n\
         \x20   <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n\
         \x20   <StartWhenAvailable>true</StartWhenAvailable>\n\
         \x20   <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\n\
         \x20   <Priority>5</Priority>\n\
         \x20 </Settings>\n\
         \x20 <Actions Context=\"Author\">\n\
         \x20   <Exec>\n\
         \x20     <Command>{console}</Command>\n\
         \x20     <Arguments>--headless{words}</Arguments>\n\
         \x20   </Exec>\n\
         \x20 </Actions>\n\
         </Task>\n",
        user = xml_escape(&user()),
        console = xml_escape(&program::system("conhost.exe").to_string_lossy()),
        words = xml_escape(&words),
        home = xml_escape(&launch.home.to_string_lossy()),
    )
}

fn home_in_task(definition: &str) -> Option<PathBuf> {
    let (_, rest) = definition.split_once("<Documentation>")?;
    let (home, _) = rest.split_once("</Documentation>")?;
    Some(xml_unescape(home).into())
}

/// As the C library of the server takes a command line apart: backslashes only count
/// before a quote, and none of these words has one.
fn windows_quote(word: &str) -> String {
    let at_the_end = word.len() - word.trim_end_matches('\\').len();
    format!("\"{word}{}\"", "\\".repeat(at_the_end))
}

/// The only encoding that `schtasks` reads whatever the language of the system.
fn utf16(text: &str) -> Vec<u8> {
    let marked = std::iter::once(0xfeff).chain(text.encode_utf16());
    marked.flat_map(u16::to_le_bytes).collect()
}

fn from_utf16(bytes: &[u8]) -> Option<String> {
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units.iter().copied().map(u16::from_le_bytes).collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn odd() -> Launch {
        Launch {
            program: "/opt/a b/rusty\"crew".into(),
            args: vec!["serve".into(), "--home".into(), "/x/50% $HOME\\é".into()],
            path: "/usr/bin:/a&b <c>".into(),
            home: "/x".into(),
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
        let fails = || match cfg!(windows) {
            true => Step::new("cmd", ["/c", "echo nope>&2& exit 3"]),
            false => Step::new("sh", ["-c", "echo nope>&2; exit 3"]),
        };
        let error = fails().run().unwrap_err().to_string();
        assert!(error.contains("exit 3\"` failed: nope"), "{error}");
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
    fn a_task_quotes_every_word_and_keeps_the_data_folder() {
        let launch = Launch {
            program: r"C:\a b\rustycrew.exe".into(),
            args: vec!["--home".into(), r"C:\R&D <é>\".into()],
            path: String::new(),
            home: r"C:\R&D <é>\".into(),
        };
        let task = scheduled_task(&launch);
        let line =
            r#"<Arguments>--headless "C:\a b\rustycrew.exe" "--home" "C:\R&amp;D &lt;é&gt;\\"<"#;
        assert!(task.contains(line), "{task}");
        assert_eq!(home_in_task(&task), Some(launch.home));
        assert_eq!(home_in_task("<Task>"), None);
        assert_eq!(windows_quote(""), r#""""#);
        assert_eq!(windows_quote(r"\\"), r#""\\\\""#);
    }

    #[test]
    fn tasks_are_written_as_the_scheduler_reads_them() {
        let bytes = utf16("é");
        assert_eq!(bytes, [0xff, 0xfe, 0xe9, 0]);
        assert_eq!(from_utf16(&bytes).unwrap(), "\u{feff}é");
        assert_eq!(from_utf16(b"").unwrap(), "");
        assert_eq!(from_utf16(&[0, 0xd8]), None);
    }

    #[test]
    fn a_task_is_stopped_before_it_changes() {
        let steps = manager(Kind::Scheduler).install_commands(&odd()).unwrap();
        let steps: Vec<_> = steps.iter().map(Step::to_string).collect();
        let order = [
            "/DISABLE",
            "(ask the server on /x to stop)",
            "/End",
            "/Create",
            "/Run",
        ];
        assert_eq!(steps.len(), order.len());
        for (step, wanted) in steps.iter().zip(order) {
            assert!(step.contains(wanted), "{step}");
        }
        let text = manager(Kind::Scheduler).describe_uninstall();
        assert!(text.contains("/Delete"), "{text}");
    }

    #[test]
    fn property_lists_escape_every_special_character() {
        let plist = launchd_plist(&odd());
        assert!(plist.contains("<string>/usr/bin:/a&amp;b &lt;c&gt;</string>"));
        assert!(plist.contains("    <string>/x/50% $HOME\\é</string>\n"));
        assert!(plist.contains("  <key>Label</key>\n"));
        let log = log_folder(Path::new("/x")).display().to_string();
        assert!(plist.contains(&format!("<string>{log}/launchd.log</string>")));
    }
}
