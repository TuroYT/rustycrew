# RustyCrew for iPhone and iPad

Status: written without a Mac. Only GitHub's machines compile it and start it, in a simulator
(the job **iPhone and iPad app** in `platforms.yml`). Nobody has used it on a real device. There is no file to install:
whoever wants it [builds it](../ios/README.md).

The app does what the [Android app](ANDROID.md) does, except for notifications, updates and the link from
the browser. It carries the web client and the core `crates/mobile`, unchanged, with Swift bindings by
UniFFI. This page tells only what differs. The bridge, the routes, the session with Connect and the
words of the page are in ANDROID.md.

## What the user does and sees

1. The first screen has **Scan a code**, **Paste a link**, the address and code to type, and **Sign in to
   a server** for Connect.
2. The app names the address and asks before it pairs. iOS asks by itself whether the app may
   reach the local network, at the first try. No app can read the answer, and a refusal looks as if nothing
   answered. So when a local address does not answer, the message says where the permission is.
3. Each machine shows its route, as on Android. The app opens the last one at its start.
4. A pull from the left edge goes back: it closes what is open in the page, then leads to the list.
5. **Share** in another app, then RustyCrew: the share sheet copies the text or the files and says to open the
   app, since iOS does not let an extension open one. The app asks for the machine, the page for the
   thread. A copy that nobody takes is deleted after a day.
6. A file saved from the page goes where the user says, in the system's own screen.
7. Settings > General > This device has the lock, the version, and a line that says there are no notifications.

## Parts

| Android | Here |
|---|---|
| `https://appassets.androidplatform.net` | `rustycrew-page://app`, a scheme that `WKURLSchemeHandler` answers: a web view of Apple lets no app answer for https |
| A message port with bytes | `Bridge.script` makes the object `rustycrewShell`, with `system` set to `ios`. Bytes cross as base64 |
| `insets` | Not sent. The page reads `env(safe-area-inset-…)` |
| Keystore, StrongBox | One P-256 key for each machine in the Secure Enclave. In the simulator, which has none, an ordinary key |
| Encrypted file | AES-GCM, its key in the keychain. Neither goes into a backup |
| ZXing | `CIDetector`, on each picture and on its negative |
| A screen for shares | An extension and a folder that it shares with the app (App Group) |

`ios/Kit` holds the rules that can be tested without Apple's frameworks. The app and the extension compile the
same files.

- The bridge listens only to the main frame of our own page. Every address that is not the page's opens outside,
  and the content policy is the one of `crates/assets`.
- The keys can be used once the device has been unlocked after its start, without asking each time. The lock
  protects the screens, not the keys. It asks at the start and after a minute away, covers alerts and the
  picture among the recent apps, and opens if the device has no passcode.
- The keychain outlives an app that is deleted. An app that is installed again finds no list of machines, deletes
  the old keys and starts anew. Its old entry stays on the machine until it is removed there.
- Out of sight, the app keeps its connection for 20 s, as iOS gives about half a minute. It connects again on
  the return, and the page gets a fresh start.
- `rustycrew://pair#address=…&code=…` opens the app, which always asks first. A link to the device itself is
  refused, except by a debug build.

## What is missing, and why

| | What it needs |
|---|---|
| Notifications while the app is closed | iOS runs no service in the background, so only Apple's push service can wake the app. It needs the **paid** Apple Developer Program, a key of that account, and a server that holds the key. That would be Connect, which today reads and stores no notice. Nothing of this is built |
| A file to install, TestFlight, the App Store | The paid account too, for the signature. A free one signs for the devices of its owner, for 7 days and 3 apps |
| "Open in the app" on the pairing page | Any app can claim the scheme `rustycrew`, and would get the code. The safe kind of link (universal links) needs the paid account and a fixed domain. So the page offers nothing on an iPhone: scan inside the app, or copy the link and paste it. The code works once, and the camera app of the iPhone opens the link in Safari, which then uses it |
| Update from inside the app | iOS lets no app replace itself |
| Plain keyboard in the terminal | iOS has no such type of keyboard for a web view. Suggestions are off in the page |

**This is the owner's decision:** with the paid account, the order would be signature and TestFlight first, universal
links second, push last, since push also changes what Connect knows.

Not known: whether a free account may use an App Group. Without the group the app works, and the share sheet says
that it could not copy.

## Tests

- On any system: `swift test --package-path ios`. Messages, file names, paths that try to leave their folder,
  the content policy, shares of 0, 20 and 21 files and of one byte too many, the minute of the lock.
- In the simulator, by GitHub: the page starts and asks to connect, text and 3 MB of bytes cross both ways,
  a QR code is read in both colours, a key signs until it is deleted, the fonts, the group, the start of the core. The
  job keeps pictures of the first screen in light, dark and French, as the artifact `ios-pictures`.
- Not tried: a pairing with a real machine, Connect, the camera, Face ID, the Secure Enclave, the share sheet by hand, the
  microphone, saving a file, the keyboard over the composer, an iPad, rotation, VoiceOver, memory running out.
