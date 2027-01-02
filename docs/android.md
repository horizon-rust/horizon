# Horizon on Android

An early port: the launcher as an app that downloads Minecraft, prepares it on the phone and plays single-player worlds
with touch controls. No PC is needed at any step.

## What the app does

The app is the desktop launcher itself (`launcher/src`), built as `libhorizon_app.so` and drawn by GPUI on Vulkan or OpenGL ES.
`launcher/android` is GPUI's platform for Android. `LauncherActivity`, a `NativeActivity`, gives it a surface and does what
only Java may: the keyboard, other apps' files, notifications and starting the game. Under 640 px of width the launcher has a
phone's layout: the pages along the bottom and the rail as a drawer (`frame.rs`, `NARROW`).

What differs on a phone is in `launcher/src/android.rs` and `phone.rs`: a version folder that stands for the game in the APK,
setup, and Play. An app's window can't be a parent of its game, so Play opens `GameActivity` and starts a small process that
lives as long as the game does; the launcher watches that one as it watches any game.

1. **Setup** (the program `horizon-android-setup`, which Play starts), once per Minecraft version:
   - downloads the version `research-lock.json` pins from Mojang's servers: the jars, the libraries and the assets,
     each checked against its SHA-1. The APK holds none of Mojang's files;
   - downloads a Java 25 runtime for Android
     ([AngelAuraMC's build](https://github.com/AngelAuraMC/angelauramc-openjdk-build), the one PojavLauncher's successor
     installs), checked against the SHA-256 in `main.rs`;
   - runs `horizon-prepare` with it, the same preparation as on a desktop, then deletes Java and the downloads.
     A stopped setup keeps the files it finished.
   Setup goes on when the player leaves the app (`Working`, a foreground service with a notification).
2. **The game** (`GameActivity` and `libhorizon_android.so`): the native Rust client on Vulkan, or OpenGL ES. No Java
   runs in it.

PojavLauncher runs the Java game itself through a desktop OpenGL layer. Here Java is only a tool for step 1.

## Mods

- **Packs and WebAssembly mods** work. The setup program compiles the latter (`HORIZON_ANDROID_COMPILER`).
- **Native mods** don't work in the app yet: they are compiled for one game, and the phone has nothing to compile them with.

## Controls

- **Touch:** the settings and the layout editor are in the launcher (Settings, `touch_page.rs`). They write
  `horizon-touch.json`, one for every instance, which `GameActivity` puts beside the instance's `options.txt`; the game's
  `touch/layout.rs` defines it. In the tap modes a finger on the world is the aim (`android_touch.rs`).
- **Controllers:** a `NativeActivity` gets their events in the queue with the touches, and winit drops them.
  `controllers.rs` takes them out of the queue before winit sees them.
- **Text:** `Typing.java` is a text box the keyboard types into; the game gets its changes (`typing`, `keyboard.rs`).
- **Vibration:** the game's controller vibration, with its settings, on the controller or, when the player touches the
  screen, on the phone (`gamepad::platform::vibrate`, `GameActivity.vibrate`).
- **Gyro:** `Gyro.java` turns the phone's own turning into the view's (`tilt`, `gyro.rs`), when Settings has it on.

## Files

The game folder shows in the phone's file manager as "Horizon" (`FilesProvider`). Mods, packs and worlds opened with or
shared to the app are added to the selected instance.

## Build it

```sh
rustup target add aarch64-linux-android
export ANDROID_HOME=...          # with build-tools, a platform and an ndk
android/build.sh                 # target/android/horizon.apk, for phones
android/build.sh x86_64          # for the emulator
```

It needs a JDK 17 or newer, but no Gradle, Android Studio or Minecraft files. `HORIZON_ANDROID_GAME` takes an already built
`libhorizon_android.so`, for work on the app alone. `adb install -r target/android/horizon.apk`
installs it, or open the APK on the phone. Updates need the same signing key: `HORIZON_ANDROID_KEYSTORE`.

| Part | Where |
|---|---|
| The activities and the manifest | `android/app` |
| The game's entry, `android_main` | `android/rust/horizon-android` |
| The launcher: its window as a library, its commands as a program | `android/rust/horizon-android-launcher`, `launcher/` |
| GPUI on Android | `launcher/android` |
| Setup, a plain program that also runs on a desktop | `android/rust/horizon-android-setup` |
| Touch controls, suspend and resume | `game/interface/android_*.rs`, `window_handler.rs` (`target_os = "android"`) |

The game's files are in the app's private folder: `resources/`, `game/` (saves, `options.txt`) and `home/` (logs).
`launcher/` is the
launcher's data folder, with a `trash/` of its own: Android has none. A game plays from `play/`, links to the
resources, its instance's folder and `home/`. **Uninstalling the app deletes the worlds** (a world's menu backs it up to a file).

## Limits

- **Sign-in needs a client ID.** `HORIZON_MSA_CLIENT_ID` at build time makes an app that signs players in: like the desktop
  launcher, it starts the game only for an account that owns Minecraft: Java Edition. A fork needs an ID of its own,
  approved by Mojang ([forking.md](forking.md#microsoft-sign-in-in-a-fork)). Without one the app plays single-player worlds
  only (`--developer-single-player`) and asks the player to confirm that they own the game. Don't distribute such a build.
- **It targets API 28,** because newer targets may not run a downloaded program (the Java runtime). It installs by hand,
  not from Google Play.
- **No hosted servers, Java instances or game versions to choose:** the game is part of the app and updates with it.
