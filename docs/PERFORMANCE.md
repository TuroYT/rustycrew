# What the two apps weigh

Sizes on disk of the installed desktop apps on Linux x86_64 (Arch), measured on 31 December 2026.
MB means 1,000,000 bytes. `site/weight.json` holds the same figures for the home page.

| What | Bytes | How |
| --- | ---: | --- |
| RustyCrew 0.4.2, the desktop binary | 38,810,488 | `stat -c %s rustycrew-desktop` |
| T3 Code 0.1.16, all of the app | 722,516,128 | `du -sb /opt/t3code-bin`, from the AUR package `t3code-bin` |
| of which Electron | 288,084,065 | the same folder without `resources/` |
| WebKitGTK 4.1 2.54.5, used by RustyCrew | 145,344,000 | `pacman -Qi webkit2gtk-4.1` (138.61 MiB) |

WebKitGTK is not part of the RustyCrew figure: it is a system package that other programs share.
If nothing else on your machine uses it, installing RustyCrew adds it too.

Neither figure counts the agents (Claude Code, Codex and the others), which you install yourself.

Memory use and download sizes are not compared here.
