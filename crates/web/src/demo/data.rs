//! The machine of the demo: projects, agents, settings and devices. Its threads are in
//! [`super::threads`].

use rustycrew_proto::rpc::FolderListing;
use rustycrew_proto::*;

pub const MINUTE: Millis = 60_000;
pub const HOUR: Millis = 60 * MINUTE;
pub const DAY: Millis = 24 * HOUR;

pub fn config() -> RunConfig {
    RunConfig {
        agent: "claude".into(),
        model: Some("claude-opus-5-6".into()),
        effort: Some("high".into()),
        mode: PermissionMode::Supervised,
        plan: false,
        options: Default::default(),
    }
}

pub fn project(id: &str, name: &str, position: i64) -> Project {
    Project {
        id: id.into(),
        name: name.into(),
        path: format!("/home/ada/code/{id}"),
        is_git: true,
        default_branch: Some("main".into()),
        missing: false,
        position,
        pinned: false,
        created_at: 0,
        default_config: None,
        default_workspace: None,
        actions: Vec::new(),
        scratch: false,
        agent_browser: None,
    }
}

pub fn scratch() -> Project {
    Project {
        path: "/home/ada/.rustycrew/scratch".into(),
        is_git: false,
        default_branch: None,
        scratch: true,
        agent_browser: None,
        ..project("scratch", "No project", 0)
    }
}

fn agents() -> Vec<AgentInfo> {
    let model = |id: &str, name: &str, efforts: &[&str]| ModelInfo {
        name: name.into(),
        efforts: efforts.iter().copied().map(EffortInfo::new).collect(),
        ..ModelInfo::new(id)
    };
    let all = ["low", "medium", "high", "xhigh", "max"];
    let named = |alias: &str, model: ModelInfo| ModelInfo {
        aliases: vec![alias.into()],
        ..model
    };
    let fast = |model: ModelInfo| ModelInfo {
        options: vec![ModelOption {
            id: "fast".into(),
            label: "Fast Mode".into(),
            description: None,
            choices: Vec::new(),
            default: ModelOption::OFF.into(),
        }],
        ..model
    };
    let older = |model: ModelInfo| ModelInfo {
        legacy: true,
        ..model
    };
    let capabilities = Capabilities {
        steer: true,
        resume: true,
        fork: true,
        images: true,
        plan: true,
        mcp: true,
        modes: PermissionMode::ALL.to_vec(),
        disabled_modes: Vec::new(),
        stop_tasks: true,
    };
    let command = |name: &str, description: &str| SlashCommand {
        name: name.into(),
        description: description.into(),
        argument_hint: String::new(),
    };
    vec![
        AgentInfo {
            id: "claude".into(),
            name: "Claude Code".into(),
            driver: Driver::Claude,
            status: AgentStatus::Ready,
            version: Some("2.1.0".into()),
            models: vec![
                named("opus", model("claude-opus-5-6", "Claude Opus 5.6", &all)),
                fast(named(
                    "fable",
                    model("claude-fable-5-2", "Claude Fable 5.2", &all),
                )),
                named(
                    "sonnet",
                    model("claude-sonnet-5-6", "Claude Sonnet 5.6", &all),
                ),
                named("haiku", model("claude-haiku-5-5", "Claude Haiku 5.5", &all)),
                older(fast(model("claude-opus-5-5", "Claude Opus 5.5", &all))),
                older(model("claude-sonnet-5-5", "Claude Sonnet 5.5", &all)),
            ],
            default_model: Some("claude-opus-5-6".into()),
            commands: vec![
                command("compact", "Summarise the conversation to free context"),
                command("review", "Review the current changes"),
            ],
            capabilities: capabilities.clone(),
        },
        AgentInfo {
            id: "codex".into(),
            name: "Codex".into(),
            driver: Driver::Codex,
            status: AgentStatus::SignedOut {
                hint: "Run `codex login` in a terminal, then come back.".into(),
            },
            version: Some("0.90.0".into()),
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities {
                fork: false,
                modes: vec![
                    PermissionMode::Supervised,
                    PermissionMode::AcceptEdits,
                    PermissionMode::FullAccess,
                ],
                disabled_modes: vec![DisabledMode {
                    mode: PermissionMode::Auto,
                    reason: "Your Codex plan has no reviewer.".into(),
                }],
                ..capabilities
            },
        },
        AgentInfo {
            id: "copilot".into(),
            name: "GitHub Copilot".into(),
            driver: Driver::Acp,
            status: AgentStatus::SignedOut {
                hint: "Run `copilot login` in a terminal on the machine that runs RustyCrew."
                    .into(),
            },
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        },
        AgentInfo {
            id: "opencode".into(),
            name: "OpenCode".into(),
            driver: Driver::Acp,
            status: AgentStatus::Missing {
                hint: "Install opencode, then refresh.".into(),
            },
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        },
    ]
}

pub fn terminal(now: Millis, id: &str, project: &str, title: &str) -> TerminalInfo {
    TerminalInfo {
        id: id.into(),
        project_id: project.into(),
        thread_id: None,
        title: title.into(),
        cwd: format!("/home/ada/code/{project}"),
        cols: 80,
        rows: 24,
        exit_code: None,
        busy: false,
        created_at: now,
    }
}

pub fn hello(now: Millis) -> Hello {
    let mut ledger = project("ledger", "ledger", 1);
    ledger.actions = vec![
        ProjectAction {
            name: "tests".into(),
            command: "cargo test".into(),
            on_worktree: false,
            ..ProjectAction::default()
        },
        ProjectAction {
            name: "dev server".into(),
            command: "trunk serve".into(),
            on_worktree: false,
            ..ProjectAction::default()
        },
    ];
    let mut atlas = project("atlas", "atlas", 2);
    atlas.pinned = true;
    let mut missing = project("notes", "notes", 3);
    missing.missing = true;
    let favorite = |model: &str| FavoriteModel {
        agent: "claude".into(),
        model: model.into(),
    };
    let settings = Settings {
        default_config: config(),
        favorite_models: vec![favorite("claude-opus-5-6"), favorite("claude-haiku-5-5")],
        ..Settings::default()
    };
    Hello {
        protocol: PROTOCOL_VERSION,
        oldest_client: OLDEST_CLIENT,
        server_name: "workshop".into(),
        server_version: "0.1.0".into(),
        boot_id: "demo".into(),
        home: "/home/ada".into(),
        access: Access::Full,
        projects: vec![ledger, atlas, missing],
        threads: super::threads::list(now),
        agents: agents(),
        settings,
        schedules: vec![Schedule {
            id: "nightly".into(),
            spec: ScheduleSpec {
                name: "Update dependencies".into(),
                prompt: "Update the dependencies, run the tests and open a pull request.".into(),
                recurrence: Recurrence::Daily {
                    hour: 6,
                    minute: 30,
                    weekdays: vec![0, 1, 2, 3, 4],
                },
                target: ScheduleTarget::NewThread {
                    project_id: "ledger".into(),
                    config: config(),
                    workspace: WorkspaceKind::Worktree,
                },
                enabled: true,
                time_zone: None,
            },
            next_run_at: Some(now + 9 * HOUR),
            last_run_at: Some(now - 15 * HOUR),
            last_thread_id: Some("review".into()),
            last_error: None,
            last_status: RunStatus::Succeeded,
        }],
        terminals: vec![terminal(now, "term-1", "ledger", "zsh")],
        browser_tabs: vec![
            super::pages::tab(now - MINUTE, "page-a", "review"),
            BrowserTab {
                agent_acts: true,
                ..super::pages::tab(now, "page-b", "review")
            },
        ],
        dictation_key: false,
    }
}

pub fn dev_servers() -> Vec<DevServer> {
    [(5173, "node"), (8000, "python3")]
        .into_iter()
        .map(|(port, program)| DevServer {
            port,
            program: program.into(),
        })
        .collect()
}

pub fn folders(path: Option<&str>) -> FolderListing {
    let path = path.unwrap_or("/home/ada");
    let path = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    let names: &[(&str, bool)] = match path {
        "/" => &[("etc", false), ("home", false), ("srv", false)],
        "/home" => &[("ada", false)],
        "/home/ada" => &[
            ("code", false),
            ("Documents", false),
            ("Images de l'été", false),
        ],
        "/home/ada/code" => &[
            ("atlas", true),
            ("compiler", true),
            ("ledger", true),
            ("scratch", false),
        ],
        _ => &[],
    };
    let parent = path.rsplit_once('/').filter(|_| path != "/");
    FolderListing {
        path: path.to_owned(),
        parent: parent.map(|(parent, _)| if parent.is_empty() { "/" } else { parent }.to_owned()),
        folders: names
            .iter()
            .map(|(name, is_git)| DirEntry {
                name: (*name).into(),
                path: format!("{}/{name}", path.trim_end_matches('/')),
                is_dir: true,
                is_git: *is_git,
            })
            .collect(),
    }
}

/// The local time of an instant as `YYYY-MM-DD`, or `YYYY-MM-DDTHH` for hourly rows.
fn usage_slot(at: Millis, offset_minutes: i32, hourly: bool) -> String {
    let local = at + i64::from(offset_minutes) * MINUTE;
    let date = js_sys::Date::new(&(local as f64).into());
    let text = String::from(date.to_iso_string());
    text.get(..if hourly { 13 } else { 10 })
        .unwrap_or_default()
        .to_owned()
}

pub fn resets(now: Millis, agent: &str) -> Resets {
    if agent != "claude" {
        return Resets {
            none: Some("This account has no reset left.".into()),
            ..Resets::default()
        };
    }
    let option = |credit: &str, label: &str, description: &str, count, days: i64| ResetOption {
        credit: credit.into(),
        label: label.into(),
        description: description.into(),
        count,
        expires_at: Some(now + days * DAY),
    };
    Resets {
        options: vec![
            option(
                "session",
                "5-hour reset",
                "Refills your 5-hour limit.",
                2,
                12,
            ),
            option(
                "weekly",
                "Weekly reset",
                "Refills your weekly limit.",
                1,
                30,
            ),
        ],
        ..Resets::default()
    }
}

pub fn usage(now: Millis, offset_minutes: i32, bucket: UsageBucket) -> UsageReport {
    let hourly = bucket == UsageBucket::Hour;
    let (count, step) = if hourly { (26_i64, HOUR) } else { (420, DAY) };
    let row = |slot: String, agent: &str, model: &str, size: u64, priced: bool| UsageRow {
        day: slot,
        agent: agent.into(),
        model: model.into(),
        turns: size as u32,
        usage: TokenUsage {
            input: size * 12_000,
            output: size * 5_000,
            cache_read: size * 310_000,
            cache_write: size * 22_000,
            cost_usd: priced.then_some(size as f64 * 0.41),
        },
        unpriced: !priced,
    };
    let rows = (0..count)
        .flat_map(|n| {
            let slot = usage_slot(now - n * step, offset_minutes, hourly);
            let size = |base: u64, spread: u64| base + n as u64 % spread;
            let mut rows = vec![
                row(slot.clone(), "claude", "opus", size(9, 5), true),
                row(slot.clone(), "claude", "sonnet", size(4, 3), true),
            ];
            if n % 3 != 1 {
                rows.push(row(slot.clone(), "codex", "gpt-5", size(2, 4), n % 5 != 0));
            }
            rows
        })
        .collect();
    let limit = |label: &str, used, hours, window| LimitWindow {
        agent: "claude".into(),
        label: label.into(),
        used,
        resets_at: Some(now + hours * HOUR),
        updated_at: now,
        window_ms: Some(window),
    };
    UsageReport {
        history: None,
        rows,
        limits: vec![
            limit("5 hours", 0.42, 3, 5 * HOUR),
            limit("Week", 0.81, 60, 7 * DAY),
        ],
    }
}

pub fn devices(now: Millis) -> Vec<Device> {
    let device = |id: &str, name: &str, access, current| Device {
        id: id.into(),
        name: name.into(),
        access,
        created_at: now - 20 * DAY,
        last_seen_at: if current { now } else { now - 2 * DAY },
        current,
        client: ClientKind::Browser,
        approved_by: None,
    };
    vec![
        device("d1", "Firefox on Linux", Access::Full, true),
        device("d2", "Safari on iPhone", Access::ReadOnly, false),
    ]
}

/// The code of `http://192.168.1.4:4577/#pair=7KQF-M2XD`, an address of a private network.
const QR: [&str; 29] = [
    "#######...#####.#.##..#######",
    "#.....#.###...##.#....#.....#",
    "#.###.#..##..##.####..#.###.#",
    "#.###.#....####..###..#.###.#",
    "#.###.#.#.#...#.#.#...#.###.#",
    "#.....#..#.#.#.....#..#.....#",
    "#######.#.#.#.#.#.#.#.#######",
    ".........#######....#........",
    "#.#.#.#..#.#..#....#....#..#.",
    "..##.#.####...#..###.##..#..#",
    "########.#...#.####.##.##.###",
    "###..#..#.###..##..#.###.#.#.",
    ".##.#.#.###.....##.###.##..##",
    ".#.......##..#..##.###.###..#",
    "#..#..#.####..#.#..######.###",
    ".#...#.###.#.##..#.##.##.###.",
    "...######.##..##.#.###.#...##",
    ".###.#.##...#.##..#....##...#",
    "#.######.##..#.####.#..#.#.##",
    ".#.##..####......#.#....#.##.",
    "#.#####....#...#.#.######....",
    "........#.####.##..##...#..##",
    "#######..##...#.##.##.#.##.##",
    "#.....#..#..#####...#...#.##.",
    "#.###.#.##..#.###.########.##",
    "#.###.#..##...##.###.##..#.#.",
    "#.###.#.###.######..##.##...#",
    "#.....#..#.#.##....#..####.#.",
    "#######.###..##.###.#..##.###",
];

fn qr() -> Vec<Vec<bool>> {
    let row = |row: &&str| row.bytes().map(|module| module == b'#').collect();
    QR.iter().map(row).collect()
}

pub fn connect_request(now: Millis, url: &str) -> ConnectStatus {
    let url = format!("https://{}", url.trim_start_matches("https://"));
    let code = "7K2M-9QXD".to_owned();
    ConnectStatus {
        link: None,
        browsers: BrowserRule::Full,
        request: Some(ConnectRequest {
            link: format!("{url}/add#{code}-R4VN-08WT-5EYC"),
            approves: Some(Access::Full),
            url,
            code,
            qr: qr(),
            expires_at: now + 15 * MINUTE,
            step: ConnectStep::Waiting,
        }),
    }
}

/// Somebody opens the link soon after.
pub fn connect_goes_on(status: &mut ConnectStatus) {
    if let Some(request) = &mut status.request {
        request.step = ConnectStep::Asked {
            account: "zoe".into(),
            browser: "Firefox on Android".into(),
            address: "203.0.113.7".into(),
        };
    }
}

pub fn connect_answer(accept: bool) -> ConnectStatus {
    ConnectStatus {
        link: accept.then(|| ConnectLink {
            url: "https://connect.example.com".into(),
            account: "zoe".into(),
            state: ConnectState::Online,
            problem: None,
        }),
        request: None,
        browsers: BrowserRule::Full,
    }
}

pub fn pairing(now: Millis, origin: &str) -> Pairing {
    let code = "7KQF-M2XD".to_owned();
    Pairing {
        url: format!("{origin}/#pair={code}"),
        code,
        expires_at: now + 15 * MINUTE,
        qr: qr(),
    }
}

pub fn device_status(devices: &[Device]) -> Vec<DeviceStatus> {
    let status = devices.iter().map(|device| DeviceStatus {
        id: device.id.clone(),
        kind: DeviceKind::from_name(&device.name),
        connected: device.current,
    });
    status.collect()
}

pub fn source_tools() -> SourceTools {
    SourceTools {
        git: Some("2.52.0".into()),
        gh: Some(GhTool {
            version: "2.81.0".into(),
            signed_in: Some(true),
        }),
    }
}

pub fn editors() -> Vec<Editor> {
    [("vscode", "VS Code"), ("zed", "Zed")]
        .map(|(id, name)| Editor {
            id: id.into(),
            name: name.into(),
        })
        .into()
}

/// What can be done for each agent of [`agents`], given its state.
pub fn agent_setup(agent: &str) -> AgentSetup {
    let step = |action, command: &str| AgentStep {
        action,
        command: command.into(),
    };
    let (folder, steps) = match agent {
        "claude" => (
            Some("/home/ada/.claude"),
            vec![
                step(SetupAction::SignIn, "claude auth login"),
                step(SetupAction::Update, "claude update"),
            ],
        ),
        "codex" => (
            Some("/home/ada/.codex"),
            vec![
                step(SetupAction::SignIn, "codex login"),
                step(SetupAction::Update, "codex update"),
            ],
        ),
        "opencode" => (
            None,
            vec![step(
                SetupAction::Install,
                "curl -fsSL https://opencode.ai/install | bash",
            )],
        ),
        _ => (None, Vec::new()),
    };
    AgentSetup {
        folder: folder.map(str::to_owned),
        steps,
    }
}

pub fn agent_tools(agent: &str) -> AgentTools {
    if agent != "claude" {
        return AgentTools::default();
    }
    let server = |name: &str, origin, remote| ToolServer {
        name: name.into(),
        origin,
        remote,
        off: false,
        can_switch: true,
    };
    let skills = skills().into_iter();
    AgentTools {
        servers: vec![
            server("figma", ToolOrigin::Personal, true),
            server("database", ToolOrigin::Project, false),
        ],
        skills: skills
            .map(|skill| ToolSkill {
                key: Some(skill.name.clone()),
                off: false,
                skill,
            })
            .collect(),
        problems: Vec::new(),
    }
}

pub fn skills() -> Vec<Skill> {
    let skill = |name: &str, description: &str, source| Skill {
        name: name.into(),
        description: description.into(),
        source,
        path: None,
        agent: "claude".into(),
    };
    vec![
        skill(
            "release-notes",
            "Write the notes of a release from its commits",
            SkillSource::Project,
        ),
        skill(
            "plain-english",
            "Rewrite a text in short, plain sentences",
            SkillSource::Personal,
        ),
        skill(
            "pdf",
            "Read, fill and split PDF files",
            SkillSource::Provider,
        ),
    ]
}

pub fn repositories(now: Millis) -> Vec<RepoCandidate> {
    let found = |name: &str, remote: Option<&str>, age, sessions| RepoCandidate {
        path: format!("/home/ada/code/{name}"),
        name: name.into(),
        git_remote: remote.map(str::to_owned),
        last_active: Some(now - age),
        sessions,
    };
    vec![
        found("compiler", Some("github.com/ada/compiler"), 3 * HOUR, 12),
        found("dotfiles", None, 20 * DAY, 1),
    ]
}
