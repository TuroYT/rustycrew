# The app for iPhone and iPad

A UIKit shell around `crates/mobile`, the same core as the Android app. The design, and what is
missing, are in [docs/IOS.md](../docs/IOS.md).

## Build

On a Mac with Xcode 26, Rust, `brew install xcodegen cmake` and `cargo install --locked trunk`:

```
sh scripts/ios-prepare.sh && open ios/RustyCrew.xcodeproj
```

The script builds the core and the web client, writes `ios/Generated` and makes the project from
`project.yml`. Run it again after a change in Rust or in `project.yml`. Nothing generated is kept here.
Then choose a simulator in Xcode and press Run.

## On your own iPhone

Apple lets an app run on a device only if it is signed. A free Apple account is enough for your own:

1. Write `ios/Signing.local.xcconfig`, which git ignores. The name has to be one that nobody has taken:

   ```
   RUSTYCREW_ID = com.example.yourname.rustycrew
   DEVELOPMENT_TEAM = ABCDE12345
   ```

   The team is in Xcode, Settings, Accounts, once you have signed in there.
2. Connect the phone, turn on **Settings > Privacy & Security > Developer Mode** there, choose it in Xcode
   and press Run.
3. On the phone, trust your own name in **Settings > General > VPN & Device Management**.

With a free account the app stops opening after 7 days, until you press Run again. What it had stays.

## Folders

| | |
|---|---|
| `Kit/` | The rules that need no Apple system: messages of the page, its files, what was shared, languages |
| `KitTests/` | Their tests, which also run on Linux: `swift test --package-path ios` |
| `App/` | The screens, the keys, the web view, the camera, the lock |
| `AppTests/` | Tests inside the app, in a simulator |
| `ShareExtension/` | RustyCrew in the share sheet of other apps |
