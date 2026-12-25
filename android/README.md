# The Android app

A Kotlin shell around `crates/mobile`. The design is in [docs/ANDROID.md](../docs/ANDROID.md).

## Build

```
cd android && ./gradlew assembleDebug
```

The APK is `app/build/outputs/apk/debug/app-debug.apk`. It is signed with the debug key that the
Android tools make on each computer, and installs next to a release under the name
`app.rustycrew.debug`. No signing key belongs in this repository.

Gradle builds the core for arm64-v8a and x86_64 and writes its Kotlin side, so nothing generated is
kept here. It needs:

- JDK 21
- the Android SDK with `platforms;android-37.0`, `build-tools;37.0.0` and
  `ndk;29.0.14206865`, and `ANDROID_HOME` set to its folder
- Rust with `rustup target add aarch64-linux-android x86_64-linux-android`
- `cargo install --locked cargo-ndk`
- [Trunk](https://trunkrs.dev) and `rustup target add wasm32-unknown-unknown`, for the web client, which
  the app carries

## Try it

```
adb install app/build/outputs/apk/debug/app-debug.apk
adb shell am start -a android.intent.action.VIEW -p app.rustycrew.debug \
  -d "'rustycrew://pair#address=http%3A%2F%2F10.0.2.2%3A4577&code=7K2M-9QXD-0HTR'"
```

`10.0.2.2` is the computer that runs the emulator.
