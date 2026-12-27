# Changelog

All notable changes to this project are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.1] - 2026-12-27

### Fixed

- Some answers of OpenCode, Gemini CLI and other Agent Client Protocol agents never ended, and the
  conversation stayed at "Working": 8 of 1,200 in a test with many short turns. Claude Code and
  Codex were not affected.
- On Windows, `rustycrew service status` said that the background server was not running once it
  had run for a minute, and `rustycrew service install` then refused to replace it.

## [0.1.0] - 2026-12-27

### Added

- The server, the `rustycrew` command (`serve`, `pair`, `status`, `devices`, `service`,
  `doctor`) and a web client compiled to WebAssembly, ported from T3 Code.
- Claude Code, Codex, OpenCode, Gemini CLI and other Agent Client Protocol agents.
- A desktop window, `rustycrew-desktop`, that shows the same client, on Linux, macOS and Windows.
- Past sessions of Claude Code and Codex can be imported and continued.
- RustyCrew Connect, a relay to host yourself, and an Android app.
- A native Windows server, started as a scheduled task with `rustycrew service install`.
- Release archives for Linux, macOS and Windows and an installer for Windows, built on a version tag
  with checksums and build attestations. Each carries `LICENSE`, `NOTICE` and `THIRD_PARTY_LICENSES.txt`.
- `cargo deny` in CI, for licences, advisories and the sources of crates.
