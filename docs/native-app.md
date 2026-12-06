# Native app (Kotlin + Compose, Rust core)

The `app-native/` module is a native Android build of Celengan Sync:

- UI: Kotlin + Jetpack Compose, Material 3, `id.celengansync.nativeapp`
- Logic: `core/` crate (Rust) exposed through UniFFI — local SQLite (rusqlite), outbox,
  push/pull sync, Neon Auth sign-in and JWT retrieval
- Bridge: UniFFI-generated Kotlin bindings (`app-native/app/src/main/java/uniffi/celengan_core/`)

## Build the Rust core

Requires the Android NDK (`$ANDROID_NDK_HOME`), `cargo-ndk`, and the Android targets for the
GNU host toolchain on Windows.

```bash
rustup target add aarch64-linux-android x86_64-linux-android --toolchain stable-x86_64-pc-windows-gnu
export ANDROID_NDK_HOME="$LOCALAPPDATA/Android/Sdk/ndk/28.2.13676358"
cargo +stable-x86_64-pc-windows-gnu ndk -t arm64-v8a -t x86_64 \
  -o app-native/app/src/main/jniLibs build --release -p celengan-core
```

Regenerate the Kotlin bindings after changing the exported Rust API:

```bash
cargo +stable-x86_64-pc-windows-gnu build -p celengan-core
./target/debug/uniffi-bindgen.exe generate \
  --library "D:/Coding/GitHub/celengan-sync/target/debug/celengan_core.dll" \
  --language kotlin --no-format \
  --out-dir "D:/Coding/GitHub/celengan-sync/app-native/app/src/main/java"
```

## Build the APK

```bash
cd app-native
export JAVA_HOME="C:/Program Files/Android/Android Studio/jbr"
export ANDROID_HOME="$LOCALAPPDATA/Android/Sdk"
./gradlew.bat :app:assembleDebug --no-daemon
./gradlew.bat :app:assembleRelease --no-daemon   # R8 + shrinkResources, debug keystore
```

`jniLibs/`, `local.properties`, and `build/` are gitignored; the release signing config uses the
local debug keystore so it is only meant for on-device measurement, not store distribution.

## Auth notes

- `CoreError` is a `flat_error`, so Kotlin sees `CoreException` with a message.
- Real sign-in: `POST {authBase}/sign-in/email` with a cookie jar, then `GET {authBase}/token` for
  the JWKS-verifiable JWT the Rust API accepts. Native HTTP clients keep the cookie the WebView
  dropped.
- Blank password falls back to `POST {apiBase}/api/v1/auth/dev-login`, which the server only
  allows for emails listed in `DEV_AUTH_EMAILS`.

## Measured on MuMu emulator (x86_64), release build

| Metric | WebView APK | Native APK |
|---|---|---|
| APK size | 13.2 MB | 12.7 MB |
| Cold start | 1088 ms | 372 ms |
| Hot start | 142 ms | 169 ms |
| PSS | 136.5 MB | 71.7 MB |
| Idle CPU | 0.0% | 0.0% |
