# Build and install Spindle

[Spindle](../README.md)

## Build from source

Use Rust 1.89 or later. On Windows, install the MSVC C++ build tools. On Linux, install the development packages for ALSA, OpenGL, X11, and xkbcommon. On Ubuntu, the release build uses `pkg-config libasound2-dev libgl1-mesa-dev libx11-dev libxkbcommon-dev`. For a local generation test, start Ollama and pull a model.

On Linux, set `SPINDLE_SESSION_PASSPHRASE` to a passphrase of at least 12 characters before running Spindle or its test suite. Tests that exercise encryption can use a temporary test passphrase and a separate `SPINDLE_DATA_DIR`.

```powershell
cargo test --locked
cargo run --release --locked
cargo run --release --locked -- --cli
cargo run --release --locked -- --models
cargo run --release --locked -- --ask qwen3.5:9b "Reply with two words."
```

While Spindle is running, rebuild into a separate folder with `cargo build --release --locked --offline --target-dir target/staged`. On Windows, **Start Spindle.vbs** picks the newest build and opens Spindle without a console. **Start Spindle.cmd** shows startup diagnostics.

On Windows, Linux and Android, Spindle checks for compatible releases shortly after startup and every six hours. Failed checks retry after 30 minutes. Choose **Update** above **Settings** in the sidebar to download and verify the release. Desktop builds save the workspace and restart once verification succeeds. If drafts, edits or active work prevent a restart, finish your work and choose **Restart now**. Android opens the system installer for confirmation.

**Settings › Preferences › Updates** lets you disable automatic checks on this device or use **Check for updates** and **Download update** separately. The desktop release workflow publishes assets for a Git tag that matches the version in `Cargo.toml`. Builds from a GitHub checkout use that checkout's origin for downloads. Builds from source archives can set `SPINDLE_RELEASE_REPO` to the GitHub owner and repository.

On Windows, Linux, and Android, **Release notes** in Updates opens the published version history. **What's new** shows the notes for an available download. **Credits and licenses** is in Preferences below Updates. Refresh the [third-party notices](../THIRD-PARTY-NOTICES.md) after dependency changes with `python tools/generate-third-party-notices.py` using the Cargo source caches for both builds.

The current working directory identifies the workspace, and each workspace keeps its own chats. Start Spindle from the same folder each time (for example with **Start Spindle.vbs**). Starting the executable from its build folder opens a different, empty workspace. Projects open inside the one window from the sidebar. Desktop and interactive CLI share one session lock per workspace. Chats, pending work, attachment snapshots, and installed skills are saved in a Windows-user-encrypted session under `%LOCALAPPDATA%\Spindle\state`. Existing installs reopen their encrypted storage in place. One-shot queries use no session file.

## Android

`android/Spindle.apk` is Spindle for Android phones (64-bit ARM, Android 8 or newer). It is the same program as the desktop app, laid out in one column: the sidebar opens from the menu button at the top left, and side panels cover the conversation until you close them.

- **Install:** copy the APK to the phone and open it (allow installing from that app when Android asks), or `adb install -r android/Spindle.apk`.
- **Set up:** Settings › Sync › Join, then pair with a desktop (Add a device there, type its code on the phone, type the phone's number on the desktop). On the same Wi-Fi the phone syncs with your desktops directly.
- **Models:** add your model servers by address (for example `http://model-host.local:11434` for Ollama); `localhost` on the phone means the phone itself.
- **Microphone.** Allow Android’s permission request, then tap the microphone again. If access is disabled, open Android Settings → Apps → Spindle → Permissions. Live captions depend on the selected recognizer.
- **What's different:** Android offers isolated Java APK builds. The desktop Python and C/C++ sandbox, built-in browser, and pasting images are desktop features. Spindle syncs while the Android app is open.
- **Build:** Run `android/build-apk.sh` in Linux or WSL with a JDK, Python 3, Android SDK 34, Build Tools 34 and 35, NDK 27, and `rustup target add aarch64-linux-android`. Set `SPINDLE_ECJ_JAR` to the ECJ 4.12 jar used by the [build probe](../android/builder/README.md). Keep `android/spindle-development.keystore` for updates to this package. The renamed Android app installs separately from earlier builds. Sync shared data from the earlier app before removing it.
