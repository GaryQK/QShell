# Contributing

Bug reports, ideas and pull requests are welcome, in English or Chinese. 欢迎用中文提交。

For a larger change, please open an issue first so we can agree on the approach.

## Layout

| Path | Contents |
| --- | --- |
| `src/` | Interface: Vue 3, TypeScript, Tailwind |
| `src/features/` | One folder for each part of the app |
| `src/i18n/` | Texts. English must have the same keys as Chinese, which the type check enforces |
| `src-tauri/src/` | Backend: SSH, files, vault, sync |
| `src-tauri/gen/android/` | Android project. `MainActivity.kt` is ours; `generated/` is not |
| `docker/test/` | Servers and proxies for the integration tests |

## Checks

```sh
pnpm typecheck
pnpm test
cd src-tauri
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests that need a real server are ignored by default. To run them, start Docker, then:

```sh
sh docker/test/setup.sh
cd src-tauri && cargo test -- --include-ignored
```

The test servers listen on `127.0.0.1` only. Their passwords are public, so never expose them.

To compare the speed of two Windows builds, run `pnpm perf path\to\qshell.exe` for each while the test servers are up. It leaves entries named `vault-key-…` in the Windows Credential Manager, which you can delete.

To try the app without touching your own data, set `QSHELL_DATA_DIR` to an empty folder.

## Android

Install the Android SDK, NDK 27 and a JDK, then set `ANDROID_HOME`, `NDK_HOME` and `JAVA_HOME`.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
pnpm tauri android build --debug --apk --target aarch64
```

To sign a release, create `src-tauri/gen/android/keystore.properties`. Git ignores this file.

```properties
storeFile=/path/to/release.jks
storePassword=...
keyAlias=...
keyPassword=...
```

## iOS

This needs a Mac with Xcode. Run `pnpm tauri ios init`, then `pnpm tauri ios dev`. Nobody has built QShell for iOS yet, so expect to fix a few things, and please tell us what you find.

## Ground rules

- Secrets never go to the web page. The page learns that a password exists, not what it is.
- Quote every value that ends up in a remote command, and pass passwords on stdin.
- Never overwrite data that could not be read: a vault, a sync file or a crontab.
- Ask before anything destructive.
