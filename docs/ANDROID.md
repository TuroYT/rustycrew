# RustyCrew for Android

Status: steps A1 and A3 are built, apart from the release. The app pairs by QR code, by link or by
address and code, on the LAN and on Tailscale, and shows the whole web client for each machine. It takes
what other apps share, can ask for the fingerprint, and updates itself. No release workflow signs an APK
yet: `android/` builds a debug one. Steps A2, A4 and A5 are designed only.

The app carries the web client and a Rust core that holds the keys and the connections. Every
route uses the session of `crates/peer`, described in [CONNECT.md](CONNECT.md). Code served by
Connect never runs in it. It is useful on the LAN before Connect exists.

## A Kotlin shell with a Rust core

| Need | Tauri 2 mobile | Kotlin shell |
|---|---|---|
| Show the bundled client | Built in | `PageAssets.kt`, little code |
| Connection without a screen | Plugins are constructed with an `Activity` and loaded into its web view; the documentation covers no service. A community plugin rates survival after closing as best effort | A plain Android service owns the core |
| Keystore, camera, sharing, notification actions | Kotlin plugins, most of them to write | The same Kotlin, without the plugin layer |
| One Rust code base | Yes | Yes, through UniFFI |

**Chosen: the Kotlin shell.** The hard part is a service that works with no activity. Tauri adds
a layer there and removes none of the Kotlin. It stays a fair choice for a desktop window.

Rejected: a page that opens its own sockets. A page in a secure context may not call plain
HTTP addresses of the LAN, `/peer` refuses pages, and the connection would end with the page.

## What the user does and sees

1. Download the APK from the GitHub release and install it. First screen: **Scan a code**,
   **Enter an address**, **Sign in to Connect**.
2. **LAN or Tailscale:** scan the QR code of `rustycrew pair` or of Settings > Sharing &
   access. Today's codes work unchanged, but the app never sends the code itself: it proves
   that it knows it. The app names the machine and its address and asks before pairing.
3. **Link:** the pairing page opened in Chrome has "Open in the app". It is an `intent:` link
   that names our package, with the release page as fallback. A custom scheme alone would let
   another app receive the code. The app reads
   `rustycrew://pair#address=http%3A%2F%2F192.168.1.4%3A4577&code=7K2M-9QXD-0HTR`, so the link is
   `intent://pair#address=…&code=…#Intent;scheme=rustycrew;package=app.rustycrew;S.browser_fallback_url=…;end`.
4. **Connect:** address, name and password. Each machine then asks for its pairing code once.
5. For a LAN address, Android 17 asks for access to the local network. The app explains why
   first, and checks the permission before it connects, since a refusal looks like a timeout.
6. Machines appear with their state and route: "desk, on Wi-Fi", "vps, through Connect".
   A switcher opens one at a time.
7. **Share** text or files from another app: choose the machine, unless there is only one, then a
   thread or a new one. The composer opens filled in. Nothing leaves the phone before the thread is
   chosen; the files are then uploaded, as when they are picked in the composer, and nothing is sent to
   the agent before the user presses Send.
8. **Notifications** are turned on by the user, on a screen that states the battery cost.

## Parts

```
WebView: web client (Link::Native) --message port--> Kotlin shell --UniFFI--> crates/mobile
Service: notifications, answers ---------------------------^                   |- crates/peer
                                                                               `- sockets, routes
```

- `crates/mobile` (`cdylib`): machines, routes, connections, later notices and sharing. Only
  `android.rs` has Android types, so the rest is tested on the host, also against the real server. The workspace denies `unsafe_code`; this crate alone
  gets an exception, for the generated bindings and the start of the certificate verifier.
- `android/` (new, Gradle): activity, service, Keystore, camera, notifications, installer.
  Target: about 2,000 lines of Kotlin.
- `assets/` holds the same Trunk output as the server. The page selects `Link::Native` when the
  shell's object is present.
- The page's address is `https://appassets.androidplatform.net/`. The bridge accepts only that origin
  and the main frame. Every other request is answered 403, and outside links open in the browser.
  `PageAssets.kt` serves the files itself: `WebViewAssetLoader` can add no content policy. The policy
  repeats the one of `crates/assets`.
- All machines share this address, and so one `localStorage`. The shell writes the key of the machine in
  the page (`<meta name="rustycrew-machine">`), and the page keeps drafts and layouts under it. What
  belongs to a forgotten machine goes the next time a machine is opened.
- The bridge is the object `rustycrewShell`. Binary messages are for the core: one byte for the kind,
  then a message of `main`, a part of an `http` request, or the state of the connection. The table is
  in `crates/mobile/src/bridge.rs`. The page numbers its requests itself. Keys, tokens and Noise stay
  in the core.
- Kind 8 is for the shell, which keeps the file in the phone's downloads: the length of the name as a
  big-endian `u32`, the name, the bytes. A web view downloads nothing by itself.
- Text messages are JSON between the page and the shell, with a `type`. To the shell: `connect` (or try
  right now), `back` with `closes`, `look` with `dark`, `machines` to show the list, `switch` with `id`.
  To the page: `insets` in CSS pixels, `machines` with `current` and the `list`, `back`. The page's side
  is `crates/web/src/phone/`.
- Settings of the app live in the shell. `app` tells the page `version`, `lock`, `checks`, `update`,
  `news`, `step` and `note`. The page asks with `lock` and `checks` (`on`), `check` and `update`. The
  shell asks for the fingerprint itself, so a page cannot turn the lock off.
- `paste` asks for the clipboard, answered by `pasted` with `text`: a web view may not read it. `plain`
  with `on` says that a terminal has the focus.
- **Shared content.** The shell copies it to its cache at once, since the permission to read it ends with
  the screen that received it. It repeats `shared` (`id`, `text`, `files` with `name` and `mime`) at each
  connection until the page answers `taken`. The page reads the files at `/shared/{id}/{position}`,
  which `PageAssets.kt` serves only for the share that waits. Only `content:` addresses are read: with a
  path, another app could name a private file of this one.
- When Android ends the WebView, the core keeps its connections: `Session::reload` opens a new
  circuit on the same socket, and the page gets a fresh `Hello`. The page returns to the same address.
- In the background the shell keeps the session for 60 s, but since Android 15 the system cuts the
  network of an app out of sight after some seconds, also while its user chooses a file. The core
  tries at once on the return and when the network changes, and a file that was chosen waits for it.
- `minSdk` 31, `targetSdk` 37. ABIs: arm64-v8a, and x86_64 for the emulator.

**Routes.** The machine gives its LAN and Tailscale addresses over the encrypted session, from
the existing address list. The app tries those, then Connect 300 ms later, and keeps the first
that proves the pinned key. The phone's own key signs only for that one. The core asks for the
address list at each connection, on a short connection of its own. A phone that may only watch gets
no list and keeps the address it paired with. The app looks for a better route on a network change, on a reconnection
and on returning to the foreground, not in the middle of use, because a new route means a fresh
`Hello`. Plain HTTP is acceptable: the session is encrypted and both ends are authenticated.
Direct routes exist only if the server listens beyond 127.0.0.1.

## Phone behaviour

- **Layout:** the client's narrow layout, not a second one. Touch targets of 44 px and actions
  that need no hover are fixed in the web styles, so browsers benefit too.
- **Back:** the page reports whether something can close (menu, sheet, panel, thread). The shell
  intercepts back only then, so the system's animation to the home screen still works.
- **Keyboard and safe areas:** edge to edge. The shell passes the insets of the bars and the
  keyboard as CSS variables, `--safe-top` and the like. The composer stays above the keyboard and
  the list keeps its place.
- **Terminal:** a row with Esc, Tab, Ctrl, arrows and paste. While it has the focus, the shell gives the
  keyboard the type of a visible password, the only one with which every keyboard sends each letter at
  once and suggests nothing.
- **Rotation, split screen, process death:** the current address and drafts are restored.

## Keys and local data

- One P-256 key per machine in the Android Keystore, not exportable, in StrongBox when present.
  It does not require unlocking for each use, because the service reconnects while the phone is
  locked. An optional app lock asks for the fingerprint, the face or the PIN on opening and after a
  minute away. It covers every screen of the app and its picture among the recent apps. It protects the
  screens, not the keys. If the phone's own screen lock is removed, there is nothing left to ask for and
  the app opens.
- The Connect token and the pinned machine keys are in a file encrypted with a second Keystore key.
- Backup is disabled: a new phone is approved again.
- Pairing again with a known machine asks first. It makes a new key and keeps the old one until the
  machine has accepted the new one. The code is not spent by the question.
- Forgetting a machine revokes the device there when it can be reached, then deletes the key.
  Otherwise the app says that the revocation remains to be done on the machine.

## Notifications without Google

**Chosen: a foreground service**, off until turned on. It needs no other app and works on the
LAN alone.

- It keeps a `watch` stream open to each machine. Through Connect, one socket carries them all,
  each inside its own encrypted session, so Connect reads and stores no notice.
- When a stream opens, the machine first sends what is waiting now and what ended since the last
  notice the phone confirmed. **A notice is therefore late if the phone was away and the machine has
  gone to sleep since.** The settings screen says so. Without Connect, notices also
  need the machine's network to be reachable.
- The service type is `specialUse`. `dataSync` is limited to 6 hours a day since Android 15 and
  cannot start after a reboot.
- In Doze, Android cuts the network even for a foreground service, unless the user exempts the app
  from battery optimisation. The app asks for it. If refused, notices wait for the next
  maintenance window, and the screen says so.
- While the app is visible, heartbeats are those of CONNECT.md. In the background the far end sends them,
  every 4 minutes at first, and the phone only answers: an arriving packet wakes it, no alarm is
  needed. The phone announces the interval, and silence is judged by it. An alarm every 15 minutes
  finds dead connections.
- nginx closes a connection after 60 s without data unless configured. The app recognises cuts at a
  constant age and says "Your proxy closes idle connections after 60 s", with the setting to change.
- Android shows a permanent notification for the service, "Watching 3 machines", in a silent channel.
- **Battery, estimated and not measured:** 1 to 3 % a day on Wi-Fi, 2 to 5 % on mobile data. Step A4
  measures it on a real phone. Above 5 % it does not ship.

| Other way | Verdict |
|---|---|
| UnifiedPush | Almost no battery cost, but needs a distributor app such as ntfy and a push server. Later, as an option |
| Firebase | Needs Google |
| Periodic checks | At best every 15 minutes, useless for approvals |

**What is notified:** finished, failed, needs an approval, needs an answer. The rules are
`News::of` in `crates/web/src/notify.rs`. They move to `crates/proto`, so that the machine and the
browser apply the same ones. Opening the thread on any device removes the notification.

**Approve and decline**

- The buttons appear only for one command of at most 300 characters. Otherwise the only action is
  **Open**. Questions, plans and file changes always open the app.
- **Approve** opens a small native screen, on an unlocked phone, with the machine, the folder and the
  whole command, hidden characters made visible, and one button. The notification itself may
  show only the start of a command, and it is never proof that the end was read.
  It always means `AllowScope::Once`.
- **Decline** acts at once but asks for the unlock (`setAuthenticationRequired`, Android 12).
- One notification per request, never replaced in place, and local to the phone so that a watch does
  not repeat it. On the lock screen only "An agent needs you" is visible.
- The answer names the request on that screen. The machine already refuses one that was answered or
  closed, and the phone then says "No longer waiting".
- It travels in the device's own session, so Connect cannot create, change or replay it. A
  watch-only device gets no buttons.
- If it cannot be delivered within 20 s, the phone says "Not sent. Open". It is never sent later.

## Threats

| Threat | Answer | What remains |
|---|---|---|
| Compromised Connect | Client in the APK, pinned keys | Metadata, denial of service, the account password when typed |
| Hostile Wi-Fi | Encrypted session over plain HTTP | Blocking |
| Stolen unlocked phone | App lock, revocation on the machine | Use until revoked |
| Another app takes a pairing link | The link names our package | None known |
| Another app sends a pairing link | The app shows the address and asks | A user who accepts a false machine |
| Another app shares content | Copied, 20 files of 20 MiB at most, shown before sending | None known |
| Text from an agent attacks the page | Content policy, no remote content, narrow bridge | A flaw in the WebView |
| False update | HTTPS and Android's own signature check | Theft of the signing key |

## Build, release, update

- CI builds the web bundle, the core with `cargo ndk`, then Gradle. The signed APK goes into the same
  GitHub release as the binaries. Its name must end in `-android.apk`, which is how the app finds it.
- Android's version number comes from the one of the workspace: 0.2.13 gives 2013.
- The signing key is a CI secret with an offline copy. Losing it means that every user reinstalls.
- **Update check:** at most once a day when the app opens, against the GitHub releases API. It can be
  turned off. The app compares the versions, downloads the file, checks its size and the SHA-256 that
  GitHub computed for it, and opens Android's installer. Drafts and prereleases are not seen. Settings >
  General > This phone has the switch and the button, and the list of machines shows a found version too,
  for an app too old to open any. To try it without a release: `./gradlew assembleDebug
  -Preleases=http://10.0.2.2:PORT/latest`, with a server that answers as the GitHub API does. Only debug
  builds may use plain HTTP for this.
- **Developer verification.** Google requires apps on certified phones to be registered by a verified
  developer, also outside the Play Store. It began on 30 September 2026 in Brazil, Indonesia, Singapore and
  Thailand and extends to all countries from 2027. No Play Store account is needed. The choices are:
  - A free limited account: 50 devices, each authorised by its user. No identity document, but a
    Google account and a payments profile with legal name and address.
  - A verified account in the Android Developer Console: no limit, identity document required.
  - No registration: users go through Android's "advanced flow", which is deliberately slow.

  Start with the limited account and verify before a public release. **This is the owner's decision.**

| Dependency | Reason |
|---|---|
| `uniffi` | Kotlin bindings |
| `cargo-ndk` (tool) | Builds the core for Android |
| `rustls-platform-verifier` | Android's own certificate store. Needs its small Kotlin part and a call at start |
| `androidx.webkit` | Binary bridge |
| `androidx.activity` | Back, permissions, choosing files, edge to edge |
| CameraX, ZXing core | QR scanning offline, without Google services |

## Tests

- Core, on the host: LAN lost during a call, wrong key at a known address, all routes dead,
  a notice received twice, a clock wrong by a day, answers to closed requests.
- Emulator: pair by link, thread, terminal, attachment, sharing one and 20 pictures, one file just over 20 MiB,
  rotation, back at each level, keyboard, font at 200 %, WebView killed, local network refused.
- Notifications: forced Doze with and without the exemption, reboot, airplane mode, app swiped away,
  approve while locked, two devices answering together, commands of 300 and 301 characters, two requests
  at once, default nginx.
- LAN over plain HTTP with a recorder in the middle: no readable text and no code. Tailscale
  addresses with the local network permission refused: the app takes them for not local, since a VPN
  is not the local network, and Android's page does not say.
- Update: older version, equal version, wrong hash, other signature, no network.
- By hand on a real phone: battery over 24 hours, camera, StrongBox, one manufacturer known for
  aggressive battery saving.

## Steps

Sizes as in CONNECT.md. New code goes to `crates/mobile` and `android/`.

| Step | Needs | Delivers | Existing files touched | Size |
|---|---|---|---|---|
| A1 | C2, C3 | Built but for the signed APK: scan or open a link, several machines with a switcher, the whole app on LAN and Tailscale, back, keyboard, safe areas | `web/src/{net/,pairing.rs,layout}`, `web/styles`, `Cargo.toml`, release workflow (none exists yet) | L |
| A2 | A1, C5 | Sign in to Connect, automatic choice of route | None planned | M |
| A3 | A1 | Built: sharing, terminal key row, app lock, update check | `web/src/{composer,palette,new_thread,panel/terminal,settings,ui}` | M |
| A4 | A1, A2 for Connect | Service and notifications with **Open** only, battery measured | `web/src/notify.rs`, `proto/src`, `server/src` (`watch` stream) | L |
| A5 | A4 | Approve and decline | None planned | S |

A1 starts with a small proof: the core built for Android, one TLS connection, one signature from
the Keystore. The Kotlin shell and `crates/mobile` can then be written in parallel, as can A3 and A4.
The order over both documents is in CONNECT.md.

## Later

- UnifiedPush, for people who already run a distributor.
- F-Droid: a reproducible build and a flavour without the update check. No Google library is used from
  the start, so nothing blocks it.

Verified on the Android 16 and 17 emulators: a pairing signed by the Keystore, the question about the
local network, connection, revocation, forgetting, and Android's certificate store with a good and a
self-signed certificate. On Android 16 only, with the web client: pairing by link, a thread, a file sent
and saved, the camera's screen, the switcher between two machines, back at each level, the keyboard, rotation, font at 200 %,
dark theme, a server restart, airplane mode, 75 s of sleep, the page's process and the app's killed.
Also on Android 16: sharing text, 21 pictures, and files of exactly 20 MiB and one byte more, with the app
open, closed and locked; leaving without choosing a thread, which deletes the copies; pasting in the
terminal; the app lock at start, after 20 and 66 s away, over an open question, and without a PIN on the
phone; an update from 0.1.0 to 0.2.0 from a local server, with a wrong hash, a file cut short, the same
and an older version, and no server.
An emulator that draws without a graphics card shows parts of the page twice. This is its own fault: it
stops with `--disable-gpu-rasterization` in `/data/local/tmp/webview-command-line`.
Not verified: an update signed by another key, an update from GitHub itself, a fingerprint or a face
instead of the PIN, the lock on Android 12 where the whole window is kept out of pictures, a code read through a camera (the decoder is tested on pictures), a real phone, StrongBox,
a real Tailscale network, the battery cost, the wake-up by incoming packets in Doze and the binary
bridge under load.
