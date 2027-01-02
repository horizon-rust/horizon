#!/usr/bin/env bash
# Packages the Linux launcher as an RPM, for players who install with dnf or zypper: the binary, the libraries
# GPUI needs beside it, the applications-menu entry and the icon. As the AppImage, it needs glibc 2.35 or newer.
#
#   packaging/linux/rpm.sh BINARY VERSION OUTDIR ARCH
#
# ARCH is x86_64 or aarch64, the machine's the binary runs on: no cross-building here, as the libraries
# are the build machine's. Needs patchelf, rpmbuild and the file utilities (apt install patchelf rpm).
#
# The program in the path the menu entry names is a wrapper that sets HORIZON_LAUNCHER_NO_SELF_UPDATE=1
# and starts the launcher: the package manager owns it, so it never replaces itself (launcher/README.md,
# "Linux packagers"). The libraries come as in appimage.sh: glibc, the graphics drivers, the session's
# D-Bus and udev, and ALSA's plugins stay the machine's.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
binary=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
version=$2
out=$(mkdir -p "$3" && cd "$3" && pwd)
arch=$4
case "$arch" in
  x86_64 | aarch64) ;;
  *) echo "error: ARCH is x86_64 or aarch64, not '$arch'" >&2; exit 1 ;;
esac
name=horizon-launcher
rpm="$out/$name-linux-$arch.rpm"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
staging=$work/staging
mkdir -p "$staging/usr/bin" "$staging/usr/libexec/$name" "$staging/usr/lib/$name" \
  "$staging/usr/share/applications" "$staging/usr/share/icons/hicolor" "$staging/usr/share/licenses/$name-$version"

cp "$binary" "$staging/usr/libexec/$name/$name"
chmod 755 "$staging/usr/libexec/$name/$name"
cp "$here/../../LICENSE" "$staging/usr/share/licenses/$name-$version/"

cat > "$staging/usr/bin/$name" <<'EOF'
#!/bin/sh
# The launcher, which a package manager updates: it never replaces itself.
export HORIZON_LAUNCHER_NO_SELF_UPDATE=1
export HORIZON_LAUNCHER_DESKTOP_EXEC=/usr/bin/horizon-launcher
exec /usr/libexec/horizon-launcher/horizon-launcher "$@"
EOF
chmod 755 "$staging/usr/bin/$name"

cp "$here/horizon-launcher.desktop" "$staging/usr/share/applications/$name.desktop"
cp -R "$here/../icons/hicolor/." "$staging/usr/share/icons/hicolor/"

# Libraries that must come from the machine, as appimage.sh's `system_library` says why.
system_library() {
  case "$(basename "$1")" in
    libc.so.* | libm.so.* | libpthread.so.* | libdl.so.* | librt.so.* | libresolv.so.* | \
      libnss_*.so.* | libutil.so.* | libanl.so.* | ld-linux*.so.* | libgcc_s.so.*) return 0 ;;
    libGL.so.* | libGLX.so.* | libEGL.so.* | libOpenGL.so.* | libGLdispatch.so.* | \
      libglapi.so.* | libvulkan.so.* | libdrm.so.* | libgbm.so.* | libva.so.* | libvdpau.so.*) return 0 ;;
    libdbus-1.so.* | libsystemd.so.* | libudev.so.*) return 0 ;;
    libasound.so.*) return 0 ;;
  esac
  return 1
}

todo=("$staging/usr/libexec/$name/$name")
seen=" "
while [[ ${#todo[@]} -gt 0 ]]; do
  elf=${todo[0]}
  todo=("${todo[@]:1}")
  while read -r soname arrow path _; do
    [[ "$arrow" == "=>" && -f "$path" ]] || continue
    base=$(basename "$path")
    system_library "$path" && continue
    [[ "$seen" == *" $base "* ]] && continue
    seen+="$base "
    cp -L "$path" "$staging/usr/lib/$name/$base"
    todo+=("$staging/usr/lib/$name/$base")
  done < <(ldd "$elf")
done

command -v patchelf > /dev/null || { echo "error: patchelf is needed (apt install patchelf)" >&2; exit 1; }
patchelf --set-rpath '$ORIGIN/../../lib/horizon-launcher' "$staging/usr/libexec/$name/$name"
for lib in "$staging/usr/lib/$name"/*.so*; do
  if [[ -e "$lib" ]]; then patchelf --set-rpath '$ORIGIN' "$lib"; fi
done

missing=$(ldd "$staging/usr/libexec/$name/$name" | grep "not found" || true)
[[ -z "$missing" ]] || {
  echo "error: the launcher links libraries this machine does not have:" >&2
  echo "$missing" >&2
  exit 1
}

# What the bundled libraries provide is excluded from the requirements by soname, since the binary that
# needs them lives outside their directory. Bracket expressions, as the spec would eat backslashes.
bundled=
for lib in "$staging/usr/lib/$name"/*.so*; do
  [[ -e "$lib" ]] || continue
  soname=$(basename "$lib" | sed 's/[.+]/[&]/g')
  bundled+="${bundled:+|}$soname"
done

spec=$work/$name.spec
cat > "$spec" <<EOF
Name: $name
Version: $version
Release: 1
Summary: Launcher for Horizon, Minecraft: Java Edition rewritten in Rust
License: LGPL-3.0-or-later
URL: https://github.com/horizon-rust/horizon
# The libraries beside the launcher are its own: no other package may resolve against them.
%define __provides_exclude_from ^/usr/lib/$name/.*$
${bundled:+%define __requires_exclude ^($bundled)([(].*)?\$}

%description
Horizon is Minecraft: Java Edition rewritten in Rust. The launcher installs and starts the
game, and keeps it up to date. The game itself is downloaded on first start: it needs a
Microsoft account that owns Minecraft: Java Edition.

%prep

%build

%install
cp -a "$staging"/. %{buildroot}

%files
%license /usr/share/licenses/$name-$version/LICENSE
/usr/bin/$name
/usr/libexec/$name/$name
/usr/lib/$name
/usr/share/applications/$name.desktop
/usr/share/icons/hicolor/*/apps/horizon.*
EOF

command -v rpmbuild > /dev/null || { echo "error: rpmbuild is needed (apt install rpm)" >&2; exit 1; }
rm -f "$rpm"
rpmbuild --quiet -bb --target "$arch" --define "_topdir $work/rpm" "$spec"
mv "$work/rpm/RPMS/$arch/$name-$version-1.$arch.rpm" "$rpm"
rpm -qlp "$rpm" > /dev/null
ls -l "$rpm"
