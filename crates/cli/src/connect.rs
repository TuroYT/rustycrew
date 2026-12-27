//! `rustycrew connect`: reaching this machine from anywhere, through a server of your own.

use crate::{HomeArgs, client::Client, devices::open_data, pair::qr_lines, service};
use anyhow::{Context, bail};
use clap::{Args, Subcommand, ValueEnum};
use rustycrew_platform::stop::Asks;
use rustycrew_proto::{
    Access, BrowserRule, ConnectLink, ConnectRequest, ConnectState, ConnectStatus, ConnectStep,
    rpc::{ConnectAnswer, ConnectBrowsers, ConnectStart, ConnectStatusGet, ConnectUnlink},
};
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
    process::ExitCode,
    time::Duration,
};
use tokio::{
    sync::oneshot,
    time::{Instant, sleep},
};

const LOOKS: Duration = Duration::from_millis(500);
/// How long a new link may take to work before the command stops watching.
const ONLINE_WITHIN: Duration = Duration::from_secs(10);
/// As `rustycrew status` says that something is not running.
const NOT_ONLINE: u8 = 3;

#[derive(Debug, Subcommand)]
pub enum ConnectCommand {
    /// Put this machine in the list of your Connect server
    Link(LinkArgs),
    /// Tell which server this machine is linked to, and whether it is online
    Status(HomeArgs),
    /// Take this machine off its Connect server, also when that server is down
    Unlink(HomeArgs),
    /// Decide what browsers may do here that come through Connect. Apps are not concerned
    Browsers(BrowsersArgs),
}

#[derive(Debug, Args)]
pub struct BrowsersArgs {
    /// Left out, the command tells the rule of now
    rule: Option<Rule>,
    #[command(flatten)]
    home: HomeArgs,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Rule {
    /// As much as each browser was approved for
    Full,
    /// Watching, at most
    Watch,
    /// Nothing
    Off,
}

#[derive(Debug, Args)]
pub struct LinkArgs {
    /// Address of the server, e.g. https://connect.example.com
    url: String,
    #[command(flatten)]
    home: HomeArgs,
}

pub async fn run(command: ConnectCommand) -> anyhow::Result<ExitCode> {
    match command {
        ConnectCommand::Link(args) => link(&args.home.resolve()?, args.url).await,
        ConnectCommand::Status(home) => status(&home.resolve()?).await,
        ConnectCommand::Unlink(home) => unlink(&home.resolve()?).await,
        ConnectCommand::Browsers(args) => browsers(&args.home.resolve()?, args.rule).await,
    }
}

async fn browsers(home: &Path, rule: Option<Rule>) -> anyhow::Result<ExitCode> {
    let rule = rule.map(|rule| match rule {
        Rule::Full => BrowserRule::Full,
        Rule::Watch => BrowserRule::Watch,
        Rule::Off => BrowserRule::Off,
    });
    let rule = match (Client::connect(home).await?, rule) {
        (Some(client), None) => client.call(ConnectStatusGet {}).await?.browsers,
        (Some(client), Some(rule)) => client.call(ConnectBrowsers { rule }).await?.browsers,
        (None, None) => open_data(home)?.0.connect_browsers().await?,
        (None, Some(rule)) => {
            open_data(home)?.0.connect_browsers_set(rule).await?;
            rule
        }
    };
    println!("{}", what_browsers_may(rule));
    Ok(ExitCode::SUCCESS)
}

fn what_browsers_may(rule: BrowserRule) -> &'static str {
    match rule {
        BrowserRule::Full => {
            "Browsers that you approved can use this machine through Connect. \
             The owner of that server could change the pages it sends them."
        }
        BrowserRule::Watch => "Browsers can only watch this machine through Connect.",
        BrowserRule::Off => "Browsers cannot reach this machine through Connect. Apps can.",
    }
}

async fn link(home: &Path, url: String) -> anyhow::Result<ExitCode> {
    let client = match Client::connect(home).await? {
        Some(client) => client,
        None => start_server(home).await?,
    };
    let status = client.call(ConnectStart { url }).await?;
    let request = status.request.context("the server gave no code")?;
    print(&request);
    let give_up = ConnectAnswer {
        code: request.code.clone(),
        accept: false,
    };
    let mut asks = Asks::new().context("cannot listen to Ctrl+C")?;
    let settled = tokio::select! {
        settled = settle(&client, &request) => settled,
        _ = asks.next() => {
            println!();
            Err(anyhow::anyhow!("given up, nothing was linked"))
        }
    };
    let link = match settled {
        Ok(link) => link,
        Err(error) => {
            // It may be gone already.
            let _ = client.call(give_up).await;
            return Err(error);
        }
    };
    println!("Linked to {} as {}.", link.url, link.account);
    let online = wait_until_online(&client).await?;
    println!("{}", describe(&online));
    if !service::is_installed() {
        println!(
            "\nThis machine is offline while RustyCrew does not run. To start it with your session, \
             stop it here and run `rustycrew service install`."
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Only somebody at a terminal can say yes to a new background service.
async fn start_server(home: &Path) -> anyhow::Result<Client> {
    const MISSING: &str = "RustyCrew is not running. Start it with `rustycrew`";
    if !io::stdin().is_terminal() {
        bail!(MISSING);
    }
    println!("RustyCrew is not running.");
    ask("Run it in the background, now and each time you log in? [y/N] ")?;
    if !answer().await {
        bail!(MISSING);
    }
    service::install_default(home).await?;
    Client::expect(home).await
}

fn print(request: &ConnectRequest) {
    if io::stdout().is_terminal() && !request.qr.is_empty() {
        println!("\n{}", qr_lines(&request.qr));
    }
    println!("{}\n", request.link);
    println!("Code: {}", request.code);
    println!(
        "Open the link and sign in, or type the code at {}/add. It works once, within 15 minutes.",
        request.url
    );
    if request.approves.is_some() {
        println!("Only show the link to yourself: the browser that opens it is let in here.");
    }
}

/// Waits for somebody to open the link, asks here, and waits for the server.
async fn settle(client: &Client, request: &ConnectRequest) -> anyhow::Result<ConnectLink> {
    let mut answered = false;
    loop {
        let status = client.call(ConnectStatusGet {}).await?;
        match progress(status, &request.code)? {
            Progress::Linked(link) => return Ok(link),
            Progress::Asked(question) if !answered => {
                ask(&format!("\n{question} [y/N] "))?;
                let accept = tokio::select! {
                    accept = answer() => accept,
                    ended = until_ended(client, &request.code) => {
                        println!();
                        return Err(ended);
                    }
                };
                if !accept {
                    bail!("refused, nothing was linked");
                }
                let code = request.code.clone();
                client.call(ConnectAnswer { code, accept }).await?;
                answered = true;
            }
            Progress::Asked(_) | Progress::Waiting => sleep(LOOKS).await,
        }
    }
}

/// Why a question makes no sense any more.
async fn until_ended(client: &Client, code: &str) -> anyhow::Error {
    loop {
        sleep(LOOKS).await;
        let status = client.call(ConnectStatusGet {}).await;
        match status.and_then(|status| progress(status, code)) {
            Ok(Progress::Linked(_)) => {
                return anyhow::anyhow!("somebody answered this question in Settings");
            }
            Ok(_) => {}
            Err(error) => return error,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Progress {
    Waiting,
    Asked(String),
    Linked(ConnectLink),
}

fn progress(status: ConnectStatus, code: &str) -> anyhow::Result<Progress> {
    let request = status.request.filter(|request| request.code == code);
    let approves = request.as_ref().and_then(|request| request.approves);
    match (request.map(|request| request.step), status.link) {
        (Some(ConnectStep::Ended { message }), _) => bail!(message),
        (
            Some(ConnectStep::Asked {
                account,
                browser,
                address,
            }),
            _,
        ) => {
            let also = match approves {
                Some(Access::Full) => {
                    "The browser that opened the link can then use this machine as you.\n"
                }
                Some(Access::ReadOnly) => {
                    "The browser that opened the link can then watch this machine.\n"
                }
                None => "",
            };
            Ok(Progress::Asked(format!(
                "{also}Link this machine to account {account}, asked by {browser} ({address})?"
            )))
        }
        (Some(_), _) => Ok(Progress::Waiting),
        (None, Some(link)) => Ok(Progress::Linked(link)),
        (None, None) => bail!("this request was given up or replaced by another one"),
    }
}

fn ask(question: &str) -> io::Result<()> {
    print!("{question}");
    io::stdout().flush()
}

/// One line of the standard input. Its end means no.
async fn answer() -> bool {
    let (say, said) = oneshot::channel();
    // A thread of its own: the read cannot be cancelled, and must not hold the exit back.
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = io::stdin().read_line(&mut line);
        let _ = say.send(read.is_ok() && is_yes(&line));
    });
    said.await.unwrap_or(false)
}

fn is_yes(line: &str) -> bool {
    ["y", "yes"].contains(&line.trim().to_ascii_lowercase().as_str())
}

async fn wait_until_online(client: &Client) -> anyhow::Result<ConnectLink> {
    let deadline = Instant::now() + ONLINE_WITHIN;
    loop {
        let status = client.call(ConnectStatusGet {}).await?;
        let link = status.link.context("this machine was unlinked meanwhile")?;
        if link.state == ConnectState::Online || Instant::now() > deadline {
            return Ok(link);
        }
        sleep(LOOKS).await;
    }
}

fn describe(link: &ConnectLink) -> String {
    let state = match link.state {
        ConnectState::Online => "This machine is online there.",
        ConnectState::Connecting => "This machine is connecting.",
        ConnectState::Offline => "This machine is offline there, and tries again by itself.",
        ConnectState::Removed => "This machine is not linked there any more.",
        ConnectState::Unknown => "This program is older than the server that runs.",
    };
    match &link.problem {
        Some(problem) => format!("{state}\n{problem}"),
        None => state.into(),
    }
}

async fn status(home: &Path) -> anyhow::Result<ExitCode> {
    let mut online = false;
    match Client::connect(home).await? {
        Some(client) => match client.call(ConnectStatusGet {}).await?.link {
            Some(link) => {
                println!("Linked to {} as {}.", link.url, link.account);
                println!("{}", describe(&link));
                online = link.state == ConnectState::Online;
            }
            None => println!("{NOT_LINKED}"),
        },
        None => match open_data(home)?.0.connect().await? {
            Some(link) => {
                println!("Linked to {} as {}.", link.url, link.account);
                println!("RustyCrew is not running, so this machine is offline there.");
            }
            None => println!("{NOT_LINKED}"),
        },
    }
    Ok(if online {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(NOT_ONLINE)
    })
}

const NOT_LINKED: &str =
    "This machine is not linked. Link it with `rustycrew connect link https://your.server`.";

async fn unlink(home: &Path) -> anyhow::Result<ExitCode> {
    let unlinked = match Client::connect(home).await? {
        Some(client) => (client.call(ConnectUnlink {}).await?).map(|link| (link.url, link.told)),
        None => {
            let (store, _lock) = open_data(home)?;
            let link = store.connect().await?;
            rustycrew_server::connect::forget(home, &store).await?;
            link.map(|link| (link.url, false))
        }
    };
    match unlinked {
        None => println!("This machine was not linked."),
        Some((url, told)) => {
            println!("This machine is no longer linked to {url}.");
            if !told {
                println!(
                    "That server could not be told: remove the machine from its list there. \
                     Nobody can reach it through the list."
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(code: &str, step: ConnectStep) -> Option<ConnectRequest> {
        Some(ConnectRequest {
            url: "https://c.example".into(),
            code: code.into(),
            link: String::new(),
            approves: Some(Access::Full),
            qr: Vec::new(),
            expires_at: 0,
            step,
        })
    }

    fn linked() -> ConnectLink {
        ConnectLink {
            url: "https://c.example".into(),
            account: "ada".into(),
            state: ConnectState::Connecting,
            problem: None,
        }
    }

    #[test]
    fn only_a_clear_yes_counts() {
        for yes in ["y", "Y\n", " yes \r\n", "YES"] {
            assert!(is_yes(yes), "{yes:?}");
        }
        for no in ["", "\n", "n", "yep", "o", "y y", "\u{443}"] {
            assert!(!is_yes(no), "{no:?}");
        }
    }

    #[test]
    fn a_request_is_followed_to_its_end() {
        let of = |request, link| {
            let status = ConnectStatus {
                link,
                request,
                ..ConnectStatus::default()
            };
            progress(status, "A")
        };
        let waiting = of(request("A", ConnectStep::Waiting), None);
        assert_eq!(waiting.unwrap(), Progress::Waiting);
        // Linked before, to the server that removed the machine: the request goes on.
        let again = of(request("A", ConnectStep::Adding), Some(linked()));
        assert_eq!(again.unwrap(), Progress::Waiting);
        let asked = ConnectStep::Asked {
            account: "ada".into(),
            browser: "Firefox on Linux".into(),
            address: "1.2.3.4".into(),
        };
        let Progress::Asked(question) = of(request("A", asked), None).unwrap() else {
            panic!("not asked")
        };
        assert!(question.contains("account ada") && question.contains("(1.2.3.4)"));
        assert!(
            question.starts_with("The browser that opened"),
            "{question}"
        );
        let end = ConnectStep::Ended {
            message: "Too late.".into(),
        };
        let ended = of(request("A", end), None).unwrap_err();
        assert_eq!(ended.to_string(), "Too late.");
        let done = of(None, Some(linked())).unwrap();
        assert_eq!(done, Progress::Linked(linked()));
        assert!(of(None, None).is_err());
        assert!(of(request("B", ConnectStep::Waiting), None).is_err());
    }
}
