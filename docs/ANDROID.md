# RustyCrew for Android

Status: every step is built. The app pairs by QR code, by link or by
address and code, on the LAN, on Tailscale and through Connect, takes the best of these routes by itself,
and shows the whole web client for each machine. It takes what other apps share, can ask for the
fingerprint, and updates itself. With notifications turned on it stays connected, says when a thread needs
the user or has ended, and lets a short command be approved or declined from there. The release workflow
signs the APK once its key exists, see "Build, release, update".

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
4. **Connect:** address, name and password. The machines of the account then appear in the list, and
   follow what the server says. Each asks for its pairing code once. The QR code or the link of a machine
   behind Connect (`https://connect.example.com/m/ID/#pair=…`) works too: the app asks for the session
   first, then pairs. A server has no mail to send: for a forgotten password the app says whom to ask.
5. For a LAN address, Android 17 asks for access to the local network. The app explains why
   first, and checks the permission before it connects, since a refusal looks like a timeout.
6. Machines appear with their state and route: "On your network", "On Tailscale", "Through Connect",
   "Offline, last seen 5 minutes ago". A switcher opens one at a time and shows the route in use.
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
- The web view itself has no network. By itself it asks `content-autofill.googleapis.com` about each field
  it shows, whatever the content policy says. `cutOff` in `PageView.kt` gives it a proxy that does not exist,
  and the phone's autofill skips the page. The app's own connections are made by the core and by `Updates.kt`.
- The native screens use the web client's Atkinson fonts, corners and colours. A web view older than the
  client needs gets a message that says to update it.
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
- Settings of the app live in the shell. `app` tells the page `version`, `lock`, `update`, `step`
  and `note`. The page asks with `lock` (`on`), `check` and `update`. The shell asks for the
  fingerprint itself, so a page cannot turn the lock off.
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
the existing address list. The app tries those, then Connect 300 ms later or as soon as they have all
failed, and keeps the first that proves the pinned key. The phone's own key signs only for that one. The
core asks for the address list at each connection, on a short connection of its own. A phone that may
only watch gets no list and keeps the address it paired with, or none if it paired through Connect.
Plain HTTP is acceptable: the session is encrypted and both ends are authenticated. Direct routes exist
only if the server listens beyond 127.0.0.1.

- **From Connect to a direct route**, the session moves while it is open. The core looks for one when it
  opens, on a network change and on the return to the foreground. It moves only when no call and no file
  of the page is under way. What the page sends meanwhile waits, at most 3 s, and goes to one connection
  only. The page then gets the state `moved` and a fresh `Hello`.
- **From a direct route to Connect**, the network has gone and the connection is lost: it reconnects
  through what answers. A message that was under way is sent again with the same key, and the machine
  takes it once.
- A lost network gives no sign. Silence shows it, within the time of the heartbeats in CONNECT.md, or
  Android's notice of a network change does so earlier.

**The session of Connect.** `crates/mobile/src/connect.rs` keeps the two cookies of the server in the
encrypted file, not the password. It sends the server's own address as `Origin`, as a page would. The list
is a long request that ends when something changes. When the server says that the session has ended,
the app keeps the approvals and asks to sign in again; only then does the server say whether the account
is disabled. Signing in to another server asks first and ends the session at the other one, or says that it
could not be told. When a pairing link leads to a server that is not the one of the account, the form shows
its address as a fixed line with a warning, fills in no name and asks no password manager. A link to the
phone itself is refused, except by a debug build. What a server says about a refusal is cut to 300
characters and shown as its own words, with its address.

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

- It keeps a `watch` stream open to each machine. A phone that watches says `watch` in the handshake
  (CONNECT.md) and gets nothing else on that connection. Straight to a machine that is one socket each.
  Through Connect, one socket carries them all, each inside its own encrypted session, so Connect
  reads and stores no notice. A watch that began through Connect stays there until it reconnects.
- When a stream opens, the machine sends everything that nobody has seen yet: what waits, then what
  ended, 50 at most. The phone remembers for each machine how far it has told, by the machine's own
  clock, and tells only the rest. What waits is told again after a restart of the phone. So the
  machine keeps nothing about phones, and a wrong clock on the phone does no harm. **A notice is
  late if the phone was away and the machine has gone to sleep since.** The settings screen
  says so. Without Connect, notices also need the machine's network to be reachable.
- The machine waits 3 s before it tells something, so a thread that is open on a computer does not
  ring the phone.
- The service type is `specialUse`. `dataSync` is limited to 6 hours a day since Android 15 and
  cannot start after a reboot. After a reboot the service starts once the phone has been unlocked.
- In Doze, Android cuts the network of apps in the background, but not of an app with a foreground
  service: seen on Android 16, where a notice arrives in forced deep Doze without any exemption. After a
  crash Android also starts the service again. The exemption from battery optimization is still asked for
  when notifications are turned on, because many phone makers stop such apps anyway, and because
  without it the alarm may not start a service that is gone. A refusal changes nothing else.
- While the app is visible, heartbeats are those of CONNECT.md. In the background the far end sends them,
  every 4 minutes, and the phone only answers: an arriving packet wakes it, no alarm is needed. The
  phone announces the interval, and silence is judged by it. An alarm every 15 minutes, and each
  change of the network, finds dead connections.
- A machine that does not answer is tried again after 2 s, then twice as long each time, up to 5 minutes. The
  alarm, a change of the network and the return to the app try at once.
- nginx closes a connection after 60 s without data unless configured. After three cuts at the same age the
  app asks for heartbeats at three quarters of it, and says under the machine "Your proxy closes idle
  connections after 60 s", with the setting to change. It learns this anew when the service restarts.
- Android shows a permanent notification for the service, "Watching 3 machines", in a silent channel.
- A page that nobody sees is disconnected after a minute and stays so, whatever it asks for: its own
  heartbeats, every 20 s, would cost more than the watch.
- **At rest, measured** on the Android 16 emulator, 30 minutes in deep Doze, two machines reached directly,
  by `dumpsys batterystats`: 13 wake-ups by Wi-Fi, 67 packets, 3.1 KB, one alarm, 35 ms with a wake lock
  and 0.8 s of processor for the app and its page. That is about 150 KB and 620 wake-ups by Wi-Fi a day.
  Behind a proxy that cuts after 60 s, a machine sends 41 signs in that time instead of 8.
  **The share of the battery is not known:** an emulator has no radio and never sleeps. The estimate stays at 1 to
  3 % a day on Wi-Fi and 2 to 5 % on mobile data until a real phone has shown it. Above 5 % it does not ship.

| Other way | Verdict |
|---|---|
| UnifiedPush | Almost no battery cost, but needs a distributor app such as ntfy and a push server. Later, as an option |
| Firebase | Needs Google |
| Periodic checks | At best every 15 minutes, useless for approvals |

**What is notified:** finished, stopped by a restart, failed, needs an approval, needs an answer. The rules are
`News::of` in `crates/proto`, for the machine and the browser alike. The page
also has two sounds of its own (Settings, General, Sounds). In the app they ring only while the page is
on the screen. Away from it, the sound of Android's notification is the only one. There is one notification for each
request that waits, or for the end of a turn. Opening the thread on any device removes them, and an
answer removes its own. A switch leaves
finished turns out. While a machine is on the screen, its notices
make no sound: the page tells them itself. On a locked phone that hides private content, only "An agent
needs you" and the like appear. The app lock comes before the thread.

**Approve and decline**

- The buttons appear only for one command of at most 300 characters. Otherwise the only action is
  **Open**. Questions, plans and file changes always open the app. So does a command that comes with a
  parameter which the machine does not know as harmless (`crates/server/src/http/peer/asked.rs`), such as
  rights outside the sandbox or variables, one whose folder is not clear, and one with a reason of more
  than 1,000 characters. The folder is clear only when the agent names it: a shell keeps the folder of an
  earlier `cd`. Claude Code tells it through a `PreToolUse` hook, which changes nothing else.
- **Approve** opens a small native screen (`ApproveActivity.kt`), on an unlocked phone, with the machine,
  the thread, what the agent says about it, the folder and the whole command, hidden characters made
  visible, and one button right below the command. The words of the agent are one paragraph with a bar
  beside it, so they cannot draw a second command. Hebrew and Arabic words keep their place among the
  others. The button wakes up 0.7 s after the command can be seen: not behind the app lock, and anew after
  each return. No window of another app may lie over this or any other screen of the app. The notification itself may show only the start of a command, and it is never
  proof that the end was read. It always means `AllowScope::Once`. The app lock comes before this screen.
- **Decline** acts at once but asks for the unlock (`setAuthenticationRequired`, Android 12). It does not
  ask for the app lock. An app that may read the notifications can press the button without the unlock, so
  the service does nothing while the phone is locked, and the notice stays.
- One notification per request, never replaced by another request, and local to the phone so that a watch
  does not repeat it. Hidden characters are made visible in the title too. On a locked phone that hides
  private content, only "An agent needs you" is visible, without buttons. By default Android hides
  nothing there. So the command is left out while the phone is locked or the app lock is on, also from the
  notices that were there when the screen went off. The title and the name of the machine stay.
- The answer names the request on that screen. The machine already refuses one that was answered or
  closed, and the phone then says "No longer waiting".
- It travels in the device's own session, on a short connection of its own over the usual routes
  (`crates/mobile/src/answer.rs`), so Connect cannot create, change or replay it. The machine sends the
  command only to a device with full access: a watch-only device gets no buttons.
- If it cannot be delivered within 20 s, the phone says "Not sent" and offers **Open**. Until the machine is
  reached it tries again each second. It is never sent later: the answer says how much of the 20 s is
  left (`within_ms`), and the machine refuses it when more has passed since it opened the connection. So a
  network, a proxy or a Connect server that holds the answer back cannot have it used afterwards. Both sides
  also look at the time of day, since their other clock stops while they sleep. A refusal for this reason
  has a code of its own (`too_late`): the request still waits, so the phone says "Not sent".
- When the answer left and no word came back, nobody can know whether it arrived. The phone then says "No
  answer from the machine" and offers **Open**, not that it was not sent. It says the same after an error
  inside the machine, since the agent may have the answer then.

## Threats

| Threat | Answer | What remains |
|---|---|---|
| Compromised Connect | Client in the APK, pinned keys | Metadata, denial of service, the account password when typed |
| Hostile Wi-Fi | Encrypted session over plain HTTP | Blocking |
| Stolen unlocked phone | App lock, revocation on the machine | Use until revoked |
| Another app takes a pairing link | The link names our package | None known |
| Another app sends a pairing link | The app shows the address and asks. Before a password is typed for an unknown server, it says so | A user who accepts a false machine or server |
| Another app shares content | Copied, 20 files of 20 MiB at most, shown before sending | None known |
| Text from an agent attacks the page | Content policy, no remote content, narrow bridge | A flaw in the WebView |
| Another app covers what is approved or typed | Android hides its windows over every screen and question of the app, and the button waits 0.7 s | None known |
| Another app that may read the notifications | It can press Decline only while the phone is unlocked, and never Approve | It reads the notices, commands included, and can decline |
| Stolen locked phone | The command is left out of the notices | The titles of threads, unless Android hides private content |
| A command that hides what it does | Shown whole with hidden characters as codes and its words in order, right above the button | A user who approves without reading |
| False update | HTTPS and Android's own signature check | Theft of the signing key |

## Build, release, update

- The release workflow builds the APK with Gradle, which builds the web bundle and the core itself. The
  signed APK goes into the same GitHub release as the binaries, in `SHA256SUMS` and with an attestation
  like them. The release does not wait for it: `scripts/add-android.sh` adds it once both are ready.
  Its name, `rustycrew-v0.2.13-android.apk`, must end in `-android.apk`: that is how the app finds it.
- A second job signs it, on a machine where nothing of the build has run. Without the two secrets,
  or when the APK cannot be built or signed, the release has no app and the run fails. Once the cause is gone,
  "Re-run failed jobs" adds the app. Before it is added, `scripts/check-release.sh` compares the certificate
  of the APK with the one of our key, whose SHA-256 is in that script: a new key has to be written there. A manual run builds the APK and leaves it
  unsigned, in the artifact `unsigned-android`.
- `-Plicenses=FILE` puts the licences of the Rust crates in the APK, next to `LICENSE` and `NOTICE`, in
  `assets/licenses`. The release job passes the file of `scripts/third-party-licenses.sh` and checks the APK.
  `NOTICE` names the Kotlin and Java libraries: add a new one there.
- Android's version number comes from the one of the workspace: 0.2.13 gives 2013.
- The signing key is held in two secrets, `ANDROID_KEYSTORE` (a PKCS12 file in base64, with the key under
  the name `rustycrew`) and `ANDROID_KEYSTORE_PASSWORD`. They belong to the GitHub environment `release`,
  which only tags `v*` may use. As secrets of the repository, a changed workflow on any branch could read
  them. The owner makes all this once, on their own computer, with JDK and `gh`. First the environment
  (GitHub has it for public repositories, and for private ones with a paid plan):

  ```
  gh api -X PUT repos/TuroYT/rustycrew/environments/release \
    -F 'deployment_branch_policy[protected_branches]=false' \
    -F 'deployment_branch_policy[custom_branch_policies]=true' &&
  gh api -X POST repos/TuroYT/rustycrew/environments/release/deployment-branch-policies \
    -f name='v*' -f type=tag
  ```

  Then the key. The password is asked for twice, first to make it, then to store it:

  ```
  keytool -genkeypair -storetype PKCS12 -keystore rustycrew-release.p12 -alias rustycrew \
    -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=RustyCrew" &&
  base64 -w0 rustycrew-release.p12 | gh secret set ANDROID_KEYSTORE --env release --repo TuroYT/rustycrew &&
  gh secret set ANDROID_KEYSTORE_PASSWORD --env release --repo TuroYT/rustycrew
  ```

  Secrets of the same names in the repository itself have to go: `gh secret delete NAME --repo
  TuroYT/rustycrew`. Whoever may push a tag `v*` can still have an app signed, so a tag ruleset should
  leave that to the owner.

  On macOS it is `base64 -i rustycrew-release.p12`. Then keep the file and the password in two safe places
  that are not GitHub, which never gives a secret back, and delete the file here. **Losing the key means
  that every user has to uninstall the app and pair again.** Whoever has it can make an update that phones accept.
- **Update check:** only when the user presses the button, against the GitHub releases API. The app
  never asks by itself. It compares the versions, downloads the file, checks its size and the SHA-256
  that GitHub computed for it, and opens Android's installer. Drafts and prereleases are not seen.
  While the latest release has no APK, the app says that it is the newest version.
  Settings > General > This phone has the button, and so does the list of machines, for an app too old
  to open any. To try it without a release: `./gradlew assembleDebug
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
| A1 | C2, C3 | Built: scan or open a link, several machines with a switcher, the whole app on LAN and Tailscale, back, keyboard, safe areas | `web/src/{net/,pairing.rs,layout}`, `web/styles`, `Cargo.toml`, release workflow | L |
| A2 | A1, C5 | Built: sign in to Connect, its machines in the list, pairing through it, automatic choice of route | `web/src/phone/{frames,link,mod}.rs` | M |
| A3 | A1 | Built: sharing, terminal key row, app lock, update check | `web/src/{composer,palette,new_thread,panel/terminal,settings,ui}` | M |
| A4 | A1, A2 for Connect | Built: service and notifications with **Open** only. The battery of a real phone is not measured | `web/src/notify.rs`, `proto/src`, `server/src` (`watch` stream) | L |
| A5 | A4 | Built: approve and decline, and the signed APK in the release | `proto/src`, `server/src` (requests on the `watch` stream, `within_ms`), `web/src/thread/approval.rs` | S |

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
Step A2, on Android 16, against the real servers of both programs: sign-in with an empty field, a wrong
password, a disabled account and the right one; the list following a machine that stops and starts;
pairing by code and by link through Connect, also from a phone that has to sign in first; Wi-Fi off with
a LAN that falls silent, then back, with the route shown each time; Connect stopped and started; signing
out. On the host, in `crates/mobile/src/tests/connect.rs`: a message under way when the LAN is lost, 300
calls during the return to it, an upload that holds the return back, all routes dead, another machine at
the known address, a machine linked again under a new id.
Step A4, on Android 16, against real servers with an agent that costs nothing: the permission refused and
given; each kind of notice, with the app open, behind another one and swiped away; the tap that leads
to the thread in each case, also through the app lock; a visit on another device, which removes the notice;
forced deep Doze with and without the exemption; the process killed in Doze; a reboot; an update of the app;
airplane mode, with what was missed told 4 s after it; a machine that stops and starts; a proxy that cuts
after 60 s, recognised after three cuts and then held for eight minutes; the switch tapped many times in a row.
On the host, in `crates/mobile/src/tests/watch.rs`: two phones at once, and one line to Connect that
carries two machines and ends with the last.
Step A5, on Android 16, with two machines reached only through Connect and an agent that costs nothing:
approve and decline, each also from the lock screen with a PIN, where nothing is sent before the PIN;
commands of 300 and 301 characters; a file edit; a character that turns the text around; a request
answered elsewhere while its screen was open; Connect stopped, "Not sent" after 20 s, and the command
never run once Connect was back; a device paired again as watch-only, whose buttons go away at once; the
app lock before the approval; and, once the page is closed, a single connection for both machines. The
release build, shrunk and signed by the commands of the workflow with a debug key, paired directly and
approved a command. On the host: an answer to a request already closed, two requests at once, an answer held
back on its way, and one whose reply never comes.
An emulator that draws without a graphics card shows parts of the page twice. This is its own fault: it
stops with `--disable-gpu-rasterization` in `/data/local/tmp/webview-command-line`.
Version 0.1.1 again, against real servers with an agent that costs nothing. On Android 16: pairing by link, by
address and code, through Connect, and from the page of the server in Chrome with **Open in the app**; approvals in
the page, in the shade and on the native screen; the keyboard in both directions, also in the forms; dark and light;
rotation with a draft; back at each level; 25 and 75 s in the background; the server and Connect stopped and
started; signing out of Connect; the font at 200 % on the native screens; the release build, signed with a debug
key. On Android 17, with memory pages of 16 KB: pairing with the question about the local network, notifications,
an approval from the shade, a locked phone that shows no command, keyboard, rotation and dark theme. On Android 12,
whose web view is version 91: first start, pairing, and the message that this web view is too old.
What leaves the phone was recorded for the user of the app on 16 and 17: only the paired servers, and
`api.github.com` only after the button for a new version was pressed.
The Android job of the release was run step by step from a clean clone on Linux, with an empty Gradle folder, and
its APK signed by the same command with a debug key.
Not tried on a device yet: Decline sent by another app, the form for the server of a link, the order of the
approval screen, Hebrew or Arabic in a command, and the page on Android 12 to 15 with a current web view.
Not verified: the release jobs on GitHub with a real key and the environment `release`, two devices answering at the same instant, another app's window over the approval screen, an update signed by another key, an update from GitHub itself, a fingerprint or a face
instead of the PIN, the lock on Android 12 where the whole window is kept out of pictures, a code read through a camera (the decoder is tested on pictures), a real phone, StrongBox,
a real Tailscale network, the battery cost, the wake-up of a sleeping phone by incoming packets, what phone
makers do to a service, notifications and approving on Android 12 to 15, and the binary bridge under load.
