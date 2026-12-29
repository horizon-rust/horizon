#!/bin/sh
# Builds the Android app: target/android/horizon.apk (docs/android.md). No Gradle or Android Studio.
#   android/build.sh [arm64-v8a|x86_64]     x86_64 is for the emulator
# HORIZON_ANDROID_GAME takes an already built libhorizon_android.so instead of building the game,
# for work on the app alone: it must be from this game version.
# HORIZON_ANDROID_KIT takes the mod kit, OUT of `tools/prebuilt_game.py build OUT --phone TARGET`:
# with it the app builds native mods. It must be from this commit.
# Needs ANDROID_HOME (build-tools, a platform, an ndk), a JDK 17 or newer, and the Rust target.
# HORIZON_ANDROID_KEYSTORE signs with your own key (alias "horizon", password in
# HORIZON_ANDROID_KEYSTORE_PASSWORD); without it, a debug key made once in ~/.android.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
abi=${1:-arm64-v8a}
case "$abi" in
    arm64-v8a) triple=aarch64-linux-android ;;
    x86_64) triple=x86_64-linux-android ;;
    *) echo "unknown ABI $abi" >&2; exit 2 ;;
esac
min_sdk=28
# See AndroidManifest.xml.
target_sdk=28

newest() { ls -d "$1"/* | sort -V | tail -1; }
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
tools=$(newest "$ANDROID_HOME/build-tools")
platform=$(newest "$ANDROID_HOME/platforms")/android.jar
ndk=${ANDROID_NDK_HOME:-$(newest "$ANDROID_HOME/ndk")}
llvm=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*)

variable=$(echo "$triple" | tr - _)
upper=$(echo "$variable" | tr '[:lower:]' '[:upper:]')
export "CC_$variable=$llvm/bin/$triple$min_sdk-clang"
export "CXX_$variable=$llvm/bin/$triple$min_sdk-clang++"
export "AR_$variable=$llvm/bin/llvm-ar"
export "CARGO_TARGET_${upper}_LINKER=$llvm/bin/$triple$min_sdk-clang"
# Phones with 16 KiB pages load only libraries aligned for them.
export "CARGO_TARGET_${upper}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384"
game=${HORIZON_ANDROID_GAME:-}
if [ -n "$game" ]; then
    cargo build --locked --profile fast --target "$triple" -p horizon-android-setup
else
    cargo build --locked --profile fast --target "$triple" -p horizon-android -p horizon-android-setup
    game="$root/target/$triple/fast/libhorizon_android.so"
fi
# The launcher's commands: in the launcher's own workspace's folder, which has its dependencies.
(cd android/rust/horizon-android-launcher &&
    CARGO_TARGET_DIR="$root/launcher/target" cargo build --locked --release --target "$triple")

out="$root/target/android"
built="$root/target/$triple/fast"
stage="$out/stage"
rm -rf "$stage"
mkdir -p "$stage/apk/lib/$abi" "$stage/res/font" "$stage/res/drawable-nodpi" "$stage/classes" "$stage/gen"
strip="$llvm/bin/llvm-strip"
"$strip" -o "$stage/apk/lib/$abi/libhorizon_android.so" "$game"
# Programs, named as libraries so that Android unpacks them where they may be run.
"$strip" -o "$stage/apk/lib/$abi/libhorizon_setup.so" "$built/horizon-android-setup"
"$strip" -o "$stage/apk/lib/$abi/libhorizon_launcher.so" \
    "launcher/target/$triple/release/horizon-android-launcher"
cp "$llvm/sysroot/usr/lib/$triple/libc++_shared.so" "$stage/apk/lib/$abi/"

# The version folder that setup prepares from: Horizon's own files only.
parity=mods/horizon/src/test/java/dev/horizonlab/parity
mkdir -p "$stage/apk/assets/setup/$parity"
cp research-lock.json "$stage/apk/assets/setup/"
cp "$parity"/*.java "$stage/apk/assets/setup/$parity/"

# What the game's WebAssembly mods share.
cargo run --locked -p cargo-horizon-mod -- wasm-std "$stage/apk/assets/horizon-wasm-std.wasm"

kit=${HORIZON_ANDROID_KIT:-}
if [ -n "$kit" ]; then
    # Unpacked by the launcher program's kit.rs, which has no more than `xz -9`'s memory for it.
    python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["commit"])' \
        "$kit/horizon-prebuilt.json" > "$stage/apk/assets/mod-kit.txt"
    mkdir "$stage/kit"
    ln -s "$kit" "$stage/kit/sdk"
    ln -s "$kit-tools" "$stage/kit/tools"
    # The game's own source, which engine mods change (`developer-source.tar` of the launcher).
    git archive --format=tar -o "$stage/kit/source.tar" "$(cat "$stage/apk/assets/mod-kit.txt")" \
        -- . ':!launcher' ':!docs/*.png' ':!docs/images' ':!docs/screenshots' ':!mods/horizon/src' \
        ':!.github' ':!packaging' ':!tools/port_map' ':!tools/lang_review'
    tar -C "$stage/kit" -chf - sdk tools source.tar | xz -9 -T2 > "$stage/apk/assets/mod-kit.tar.xz"
fi

cp -R android/app/res/. "$stage/res/"
# The launcher's own mark, icons and fonts.
cp packaging/icons/hicolor/256x256/apps/horizon.png "$stage/res/drawable-nodpi/mark.png"
python3 android/glass_icons.py "$stage/res/drawable"
font() { cp "crates/horizon-theme/fonts/$1.ttf" "$stage/res/font/$2.ttf"; }
font Geist-Regular geist_regular
font Geist-Medium geist_medium
font Geist-SemiBold geist_semibold
font GeistMono-Regular geist_mono
font BricolageGrotesqueDisplay-SemiBold bricolage_display
font BricolageGrotesqueHeading-SemiBold bricolage_heading
"$tools/aapt2" compile --dir "$stage/res" -o "$stage/res.zip"
"$tools/aapt2" link -I "$platform" --manifest android/app/AndroidManifest.xml \
    --min-sdk-version "$min_sdk" --target-sdk-version "$target_sdk" \
    --version-code "$(($(git log -1 --format=%ct) / 60))" --version-name "$(git describe --always --dirty)" \
    --java "$stage/gen" -o "$stage/unsigned.apk" "$stage/res.zip"
find android/app/java "$stage/gen" -name '*.java' > "$stage/sources"
javac -nowarn -Xlint:-options --release 11 -cp "$platform" -d "$stage/classes" @"$stage/sources"
find "$stage/classes" -name '*.class' > "$stage/class-files"
"$tools/d8" --release --min-api "$min_sdk" --lib "$platform" --output "$stage/apk" \
    @"$stage/class-files"
(cd "$stage/apk" && zip -qr -n .xz "$stage/unsigned.apk" .)

password=${HORIZON_ANDROID_KEYSTORE_PASSWORD:-android}
keystore=${HORIZON_ANDROID_KEYSTORE:-}
if [ -z "$keystore" ]; then
    keystore="$HOME/.android/horizon-debug.keystore"
    mkdir -p "$HOME/.android"
    [ -f "$keystore" ] || keytool -genkeypair -keystore "$keystore" -alias horizon \
        -storepass "$password" -keypass "$password" -keyalg RSA -keysize 2048 -validity 10000 \
        -dname "CN=Horizon debug"
fi
"$tools/zipalign" -f 4 "$stage/unsigned.apk" "$stage/aligned.apk"
HORIZON_KS_PASS=$password "$tools/apksigner" sign --ks "$keystore" --ks-key-alias horizon \
    --ks-pass env:HORIZON_KS_PASS --out "$out/horizon.apk" "$stage/aligned.apk"
echo "$out/horizon.apk"
