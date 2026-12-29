---
title: Desktop window
description: The same page in a window of its own, with a server that starts and stops with it.
group: Set up
order: 22
---

# Desktop window

`rustycrew-desktop` shows the web client in a window instead of a browser tab. The browser's own
shortcuts, such as `Ctrl+N` or `Ctrl+1`, then belong to RustyCrew.

It was tried by hand on Linux. On macOS it is compiled by the tests but nobody has run it yet.
On Windows it is tested on GitHub's machines only. It needs Microsoft Edge WebView2, which Windows 11
has; if it is missing, the program says where to get it. `Alt` shows the menu.

## Install it

On Windows it comes with the installer. On Linux, download `rustycrew-desktop-….tar.gz` from the
[latest release](https://github.com/TuroYT/rustycrew/releases/latest), unpack it, copy the program to its final place and add it to the menu:

```sh
tar -xzf rustycrew-desktop-*.tar.gz
install -D rustycrew-desktop-*/rustycrew-desktop ~/.local/bin/rustycrew-desktop
~/.local/bin/rustycrew-desktop --add-to-menu
```

It needs GTK 3 and WebKitGTK 4.1, which many desktops have already. On macOS you have to build it.

To play videos and sounds of a project on Linux, WebKitGTK also needs GStreamer plugins: the "good"
ones for MP4, WebM and MP3, and `libav` for H.264 and AAC.

| System | Command |
|---|---|
| Debian, Ubuntu | `sudo apt install gstreamer1.0-plugins-good gstreamer1.0-libav` |
| Fedora | `sudo dnf install gstreamer1-plugins-good gstreamer1-plugin-libav` |
| Arch | `sudo pacman -S --needed gst-plugins-good gst-libav gst-plugins-bad` |

## Build it

On Linux it needs development files of GTK 3, WebKitGTK 4.1 and D-Bus (macOS and Windows need nothing
more):

| System | Command |
|---|---|
| Debian, Ubuntu | `sudo apt install libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev` |
| Fedora | `sudo dnf install gtk3-devel webkit2gtk4.1-devel dbus-devel` |
| Arch | `sudo pacman -S --needed gtk3 webkit2gtk-4.1 dbus` |

Then, in the source folder, after the [web client](getting-started.md):

```sh
cargo build --release -p rustycrew-desktop
target/release/rustycrew-desktop
```

On Windows the program is `target\release\rustycrew-desktop.exe`.

On Linux, `rustycrew-desktop --add-to-menu` puts it in the applications menu, and
`--remove-from-menu` takes it out. Copy the program to its final place first, because the menu
keeps its path.

## Which server it uses

- If a server already runs on the data folder, the window uses it. Closing the window leaves it
  running.
- If not, the window starts one. It ends with the window. If an agent is working, closing asks
  first: "An agent is still working. Quitting stops it."

`--home` chooses another data folder. There is one window for each data folder.

## When it does not open

The window says "RustyCrew could not start" and shows the reason, with **Try again**, **Copy
details** and **Open logs**. Its logs are `desktop.*.log` in the `logs` folder of the
[data folder](settings-and-data.md).

If an agent works in your terminal but the window does not find it, start the window from that
terminal once. Started from a menu, it asks your login shell for the `PATH` and waits at most 5
seconds for it.
