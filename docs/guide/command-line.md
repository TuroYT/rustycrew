---
title: Command line
description: The commands and options of the rustycrew program.
group: Reference
order: 31
---

# Command line

`rustycrew` without a command is the same as `rustycrew serve`. `--help` after any command shows
its options, and `rustycrew --version` the version.

Every command that talks to a server finds it through the [data folder](settings-and-data.md). If
you started the server with `--home`, give the same `--home` to the other commands.

An option wins over its environment variable.

| Exit code | Meaning |
|---|---|
| 0 | It worked. |
| 1 | It failed, with a line that starts with `error:`. For `doctor`: something needs attention. |
| 2 | The command or an option is wrong. |
| 3 | `status` and `service status`: not running. |

This list is made from the program.

<!-- generated: commands -->

### `rustycrew serve`

Start the server and open the browser.

| Option | What it does |
|---|---|
| `--host <ADDRESS>` | Address to listen on. 0.0.0.0 lets other devices of your network connect. Default: `127.0.0.1`. Environment: `RUSTYCREW_HOST`. |
| `--port <PORT>` | Port to listen on. 0 picks a free one. Default: `4577`. Environment: `RUSTYCREW_PORT`. |
| `--allow-host <NAME>` | Host name to accept besides localhost and addresses, e.g. of a reverse proxy, repeatable. Environment: `RUSTYCREW_ALLOW_HOST`. |
| `--no-open` | Do not open the browser. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew pair`

Let another device in: prints a link and its QR code.

| Option | What it does |
|---|---|
| `--read-only` | The device can watch but change nothing. |
| `--address <URL>` | Address the device will open, e.g. https://crew.example.com. Default: this machine's address on the network. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew status`

Tell whether the server is running, and where.

| Option | What it does |
|---|---|
| `--json` | Print one JSON object. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew devices list`

Show every paired device.

| Option | What it does |
|---|---|
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew devices revoke`

Cut devices off at once.

| Option | What it does |
|---|---|
| `<IDS>` | Ids shown by `rustycrew devices list`, or their last characters. |
| `--approved` | Also the devices that they approved, and those that these approved. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew connect link`

Put this machine in the list of your Connect server.

| Option | What it does |
|---|---|
| `<URL>` | Address of the server, e.g. https://connect.example.com. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew connect status`

Tell which server this machine is linked to, and whether it is online.

| Option | What it does |
|---|---|
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew connect unlink`

Take this machine off its Connect server, also when that server is down.

| Option | What it does |
|---|---|
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew connect browsers`

Decide what browsers may do here that come through Connect. Apps are not concerned.

| Option | What it does |
|---|---|
| `<RULE>` | Left out, the command tells the rule of now. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew service install`

Start the server now and at every login.

| Option | What it does |
|---|---|
| `--host <ADDRESS>` | Address to listen on. 0.0.0.0 lets other devices of your network connect. Default: `127.0.0.1`. Environment: `RUSTYCREW_HOST`. |
| `--port <PORT>` | Port to listen on. 0 picks a free one. Default: `4577`. Environment: `RUSTYCREW_PORT`. |
| `--allow-host <NAME>` | Host name to accept besides localhost and addresses, e.g. of a reverse proxy, repeatable. Environment: `RUSTYCREW_ALLOW_HOST`. |
| `--no-open` | Do not open the browser. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |
| `--dry-run` | Print the service file and the commands, and change nothing. |

### `rustycrew service uninstall`

Stop the server and remove the service. Your data stays.

| Option | What it does |
|---|---|
| `--dry-run` | Print the service file and the commands, and change nothing. |

### `rustycrew service status`

Tell whether the service is installed and running.

### `rustycrew import-t3-code`

Take over the projects, agents and settings of T3 Code.

| Option | What it does |
|---|---|
| `--yes` | Import. Without it, only shows what would change. |
| `--trust-folders` | Also add the folders that become projects: their files can then start programs. |
| `--folder <FOLDER>` | Folder of T3 Code. Default: T3CODE_HOME, then ~/.t3. |
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

### `rustycrew doctor`

Check everything RustyCrew needs on this machine.

| Option | What it does |
|---|---|
| `--home <FOLDER>` | Data folder. Default: ~/.local/share/rustycrew. Environment: `RUSTYCREW_HOME`. |

<!-- end of commands -->
