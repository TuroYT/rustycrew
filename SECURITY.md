# Security policy

## Supported versions

The latest release and `main` get fixes.

## Reporting a vulnerability

Use GitHub's private report: open
[a new report](https://github.com/TuroYT/rustycrew/security/advisories/new), which only you and the
maintainer can read. Please do not describe the problem in a public issue or pull request.

If GitHub does not offer you the form, open an
[issue](https://github.com/TuroYT/rustycrew/issues/new/choose) titled "Private security report" that
says only that you have one: no file, no steps, no guess of the impact. The maintainer then opens a
private channel for it and answers there.

Say what you found, the version or commit, your system, and the steps to reproduce it. A
short proof is better than a long theory. Do not include real tokens, pairing links or private
data: use a throwaway machine for your tests.

RustyCrew has one maintainer, who works on it in free time. The maintainer will answer as soon
as possible, say whether the report is seen as a vulnerability, and tell you when a fix is out.
No delay is promised. You may publish after a fix is released, or after 90 days if there is no
fix and no news; please say so first if you plan to.

## What counts as a vulnerability

RustyCrew lets a browser start agents, terminals and git commands as the user who runs the
server, so the question is who can reach that power, and what else leaks. These count:

- Getting into the server without a paired device, or going beyond what a device may do: a
  read-only device that changes something, opens a terminal, or reads files.
- Pairing codes or session tokens that can be guessed, reused or found in a log or a page.
- A web page that you open in another tab reaching the server (DNS rebinding, a missing
  `Origin` or `Host` check, cross-site requests).
- Reading or writing outside the workspace through the file, upload or icon routes, for example
  with symbolic links or special names on Windows.
- A folder that starts a program before you said that you trust it.
- A stored file or a project icon that runs script in the page.
- Secrets that should be hidden, such as the environment variables of an agent, shown to a client
  or written to the logs.

## What is not one

- An agent running commands, editing files or using the network with your rights. That is the
  purpose of the tool. RustyCrew does not sandbox agents. Its approvals are the
  agents' own, shown in the interface.
- Someone who already has a full-access device, or a shell on your machine under your account,
  doing what that allows.
- Starting the server with `--host 0.0.0.0` (or another address) on a network you do not
  trust, or putting it on the internet without a reverse proxy and a name allowed with
  `--allow-host`. Say it in the report if you can reach it despite that setup.
- The session cookie reaching another server on the same host name. Browsers send cookies to every
  port of a name, so a program that you open at `localhost:3000` is sent the cookie of
  `localhost:4577`. This is known: give RustyCrew
  [a name of its own](docs/guide/security.md#other-servers-under-the-same-name).
- A prompt injection in a repository, a web page or an issue that makes an agent do
  something. Report that to the agent's vendor. Report to us when RustyCrew's own
  checks are bypassed.
- Problems in Claude Code, Codex, OpenCode, Gemini CLI, GitHub Copilot or any other agent, or in `git` or `gh`.
- Reports that only show a missing header or a version number, with no way to use it.

If you are not sure, report it privately. It is better to ask than to leave a hole open.
