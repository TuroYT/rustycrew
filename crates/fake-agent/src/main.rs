//! A scripted agent that costs nothing. It speaks the protocols of the agents
//! RustyCrew drives, and keywords in the prompt choose what it does: see
//! [`scenario`].

mod acp;
mod claude;
mod codex;
mod scenario;
mod session;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    match first {
        Some("--version" | "-v") => {
            println!("{} (RustyCrew fake agent)", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("app-server") => {
            session::record_process();
            codex::run(&args[1..])
        }
        Some("acp") => {
            session::record_process();
            acp::run(&args[1..])
        }
        _ if args.iter().any(|arg| arg == "stream-json") => {
            session::record_process();
            claude::run(&args)
        }
        _ => {
            eprintln!(
                "usage: rustycrew-fake-agent --version\n       \
                 rustycrew-fake-agent -p --input-format stream-json ... (Claude Code)\n       \
                 rustycrew-fake-agent app-server (Codex)\n       \
                 rustycrew-fake-agent acp (Agent Client Protocol)\n\n\
                 Words in the prompt choose the scenario:\n  {}",
                scenario::KEYWORDS.join(", ")
            );
            ExitCode::from(2)
        }
    }
}
