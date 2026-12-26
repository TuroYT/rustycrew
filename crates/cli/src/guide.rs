//! The command reference of `docs/guide/`.

#[path = "../../../docs/generated.rs"]
mod generated;

use crate::Cli;
use clap::{Arg, Command, CommandFactory};
use generated::{cell, check};
use std::fmt::Write;

fn sentence(text: String) -> String {
    let text = cell(&text);
    match text.ends_with('.') || text.is_empty() {
        true => text,
        false => format!("{text}."),
    }
}

fn name(arg: &Arg) -> String {
    let value = arg.get_value_names().unwrap_or_default().first();
    match (arg.get_long(), value) {
        (Some(long), Some(value)) if arg.get_action().takes_values() => {
            format!("--{long} <{value}>")
        }
        (Some(long), _) => format!("--{long}"),
        (None, value) => format!("<{}>", value.map_or("VALUE", |value| value.as_str())),
    }
}

fn row(arg: &Arg) -> String {
    // Written by hand where the default depends on the machine.
    let about = arg.get_help().unwrap_or_default().to_string();
    let about = about.replace(" [default: ", ". Default: ").replace(']', "");
    let mut about = sentence(about);
    let defaults: Vec<_> = arg
        .get_default_values()
        .iter()
        .map(|value| format!("`{}`", value.to_string_lossy()))
        .collect();
    if arg.get_action().takes_values() && !defaults.is_empty() {
        write!(about, " Default: {}.", defaults.join(", ")).unwrap();
    }
    if let Some(variable) = arg.get_env() {
        write!(about, " Environment: `{}`.", variable.to_string_lossy()).unwrap();
    }
    format!("| `{}` | {about} |\n", name(arg))
}

fn describe(command: &Command, path: &str, text: &mut String) {
    let path = format!("{path}{}", command.get_name());
    let options: String = command
        .get_arguments()
        .filter(|arg| !arg.is_hide_set() && !matches!(arg.get_id().as_str(), "help" | "version"))
        .map(row)
        .collect();
    let is_leaf = !command.has_subcommands();
    if is_leaf {
        let about = sentence(command.get_about().unwrap_or_default().to_string());
        write!(text, "\n### `{path}`\n\n{about}\n").unwrap();
        if !options.is_empty() {
            write!(text, "\n| Option | What it does |\n|---|---|\n{options}").unwrap();
        }
    }
    for command in command.get_subcommands() {
        describe(command, &format!("{path} "), text);
    }
}

#[test]
fn the_guide_describes_every_command() {
    let mut text = String::new();
    describe(&Cli::command(), "", &mut text);
    check("command-line.md", "commands", &text);
}
