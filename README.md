# RustyCrew

RustyCrew runs coding agents (Claude Code, Codex, opencode, Gemini and other
[ACP](https://agentclientprotocol.com) agents) on your machine and lets you follow
and steer them from a browser. The server and the web client are both written in
Rust; the client is compiled to WebAssembly.

**Status: under construction.** The first version is being written and does not run
yet. The design is described in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[DESIGN.md](DESIGN.md).

Planned for the first version: projects and threads, approvals and questions, a
message queue, one git worktree per thread, a diff for each turn with revert, a
terminal, a file viewer, pull requests, scheduled prompts, usage, and pairing with a
phone.

The idea comes from [T3 Code](https://github.com/pingdotgg/t3code). RustyCrew is a
separate project and shares no code with it.

## License

[MIT](LICENSE)
