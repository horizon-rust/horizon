"""The prebuilt game (tools/prebuilt_game.py) for a phone, built on a computer.

Mods are compiled on the phone, by Rust's own compiler for Linux with musl: Android's kernel runs it, given musl's
loader. So the libraries mods link are Android's, while the proc-macro libraries, which that compiler loads, are musl's.
Cargo builds the macros for this computer; `rustc_wrapper.py` compiles each host library a second time for the phone.

rustc records in each crate the hash of every crate it was built with, and a macro's hash depends on the system it was
built for. `stamp` gives the phone's copy the hash of this computer's, which is the one the game's crates name.
"""

import hashlib
import io
import os
import re
import shutil
import subprocess
import tarfile
import urllib.request
from pathlib import Path

HOSTS = {"aarch64-linux-android": "aarch64-unknown-linux-musl", "x86_64-linux-android": "x86_64-unknown-linux-musl"}
WRAPPER = Path(__file__).with_name("rustc_wrapper.py")
# Read by the wrapper: the phone's compiler host, the folder for what is built for it, and musl's libraries.
HOST, OUT, LIBRARIES = "HORIZON_PHONE_HOST", "HORIZON_PHONE_OUT", "HORIZON_PHONE_LIBRARIES"

ROOT = WRAPPER.parent.parent.parent
# The crate whose `android_main` starts the game: its folder is outside crates/.
GAME = "horizon-android"
MIN_SDK = 28
# The first whose kernel policy lets the phone's compiler run (Build.java), and it has thread-locals of its own.
MODS_SDK = 31
# What GameActivity loads (a library under the executable's name, which the launcher installs), and the library in
# front of Android's libc (thread_keys.rs).
LIBRARY, KEYS = "horizon-client", "libhorizon_thread_keys.so"
# mimalloc as third_party/libmimalloc-sys builds it for the game.
ALLOCATOR = ROOT / "third_party/libmimalloc-sys/c_src/mimalloc/v3"
MIMALLOC = ("-DMI_ENABLE_LARGE_PAGES=0", "-DMI_DEBUG=0", "-DMI_BUILD_RELEASE", "-DNDEBUG")
# Phones with 16 KiB pages load only libraries aligned for them. NativeActivity finds `android_main` by name.
LINK_FLAGS = ("-C", "link-arg=-Wl,-z,max-page-size=16384")


def features(game: str) -> list[str]:
    """No `controllers`: gilrs, SDL and hidapi can't reach a pad. Android's linker looks a mod's symbols up in the
    mod's own libraries first, so only the system's allocator is one for all of them."""
    return ["--no-default-features",
            "--features", ",".join(f"{game}/{feature}" for feature in ("audio", "horizon-extras", "system-allocator"))]


def compiler(target: str, sdk: int = MIN_SDK) -> Path:
    ndk = Path(os.environ["ANDROID_NDK_HOME"])
    return next(ndk.glob("toolchains/llvm/prebuilt/*")) / "bin" / f"{target}{sdk}-clang"


def environment(target: str, out: Path) -> dict[str, str]:
    """What cargo needs to build for `target`, and every host library for the phone's compiler too, into `out`."""
    out.mkdir(parents=True, exist_ok=True)
    clang = compiler(target)
    name = target.replace("-", "_")
    return {"RUSTC_WRAPPER": str(WRAPPER), HOST: HOSTS[target], OUT: str(out),
            LIBRARIES: str(musl(HOSTS[target], out.with_name("phone-libraries") / target)),
            f"CC_{name}": str(clang), f"CXX_{name}": f"{clang}++", f"AR_{name}": str(clang.with_name("llvm-ar")),
            f"CARGO_TARGET_{name.upper()}_LINKER": str(clang)}


def crate_hash(library: Path) -> bytes:
    said = subprocess.run(["rustc", "-Zls=root", str(library)], env={**os.environ, "RUSTC_BOOTSTRAP": "1"},
                          check=True, capture_output=True, text=True).stdout
    found = re.search(r"^hash ([0-9a-f]{32}) ", said, re.MULTILINE)
    if not found:
        raise ValueError(f"rustc names no hash for {library}")
    return bytes.fromhex(found[1])


def stamp(computers: Path, phones: Path, out: Path) -> None:
    """Writes `phones` to `out` with the crate hash of `computers`: the same macro, built from the same source."""
    ours, theirs = crate_hash(computers)[::-1], crate_hash(phones)[::-1]
    data = phones.read_bytes()
    if data.count(theirs) != 1:
        raise ValueError(f"{phones} holds its hash {data.count(theirs)} times, not once")
    out.write_bytes(data.replace(theirs, ours))
    out.chmod(0o755)
    if crate_hash(out)[::-1] != ours:
        raise ValueError(f"{out} did not take the hash of {computers}")


def prepare(crate_types):
    """The staged copy's edits: `crate_types` (the libraries mods link) and the game's start as a plain library, which
    `game_library` links."""
    def edit(staged: Path) -> None:
        manifest = staged / "android/rust" / GAME / "Cargo.toml"
        text = manifest.read_text()
        kinds = 'crate-type = ["cdylib", "rlib"]'
        if text.count(kinds) != 1:
            raise ValueError(f"{manifest} no longer has {kinds}")
        manifest.write_text(text.replace(kinds, 'crate-type = ["rlib"]'))
        # The keys are a library of their own here (`game_library`), in front of libc for every library.
        library = manifest.with_name("src") / "lib.rs"
        text = library.read_text()
        keys = '#[cfg(any(target_os = "android", test))]\nmod thread_keys;\n'
        if text.count(keys) != 1:
            raise ValueError(f"{library} no longer has {keys}")
        library.write_text(text.replace(keys, ""))
        crate_types(staged)
    return edit


def game_library(target: str, out: Path, parts: Path, macros: Path, environment: dict[str, str]) -> list[str]:
    """The library that starts the game, in the package's `bin`, and the thread keys', beside the game's libraries.
    `macros` has this computer's, for its own rustc. Returns the runtime slice's files."""
    folder = out / "bin"
    folder.mkdir()
    common = ["rustc", "--edition", "2024", "--target", target, "--crate-type", "cdylib", "-C", "opt-level=3",
              "-C", f"linker={compiler(target)}", *LINK_FLAGS]
    environment = {key: value for key, value in environment.items() if key != "RUSTC_WRAPPER"}
    run = lambda *arguments: subprocess.run([*common, *map(str, arguments)], check=True, env=environment)
    # Bionic's own thread-locals, which take no memory from the allocator that uses them.
    clang, allocator = compiler(target, MODS_SDK), out / "mimalloc.o"
    subprocess.run([clang, "-c", "-O3", "-fPIC", "-fvisibility=hidden", *MIMALLOC, f"-I{ALLOCATOR / 'include'}",
                    f"-I{ALLOCATOR / 'src'}", ALLOCATOR / "src/static.c", "-o", allocator], check=True)
    run("--crate-name", "horizon_thread_keys", "--cfg", "horizon_key_library", "-C", "panic=abort",
        "-C", f"linker={clang}", "-C", f"link-arg={allocator}",
        "-C", f"link-arg=-Wl,-soname,{KEYS}", "-o", out / "deps" / KEYS,
        ROOT / "android/rust" / GAME / "src/thread_keys.rs")
    allocator.unlink()
    start = out / "start.rs"
    start.write_text("extern crate horizon_android;\n")
    library, = parts.glob("libhorizon_android-*.rlib")
    run("--crate-name", "horizon_android_start", "-C", "prefer-dynamic", "-L", f"dependency={parts}",
        "-L", f"dependency={macros}", "-L", f"dependency={out / 'deps'}", "-L", f"native={out / 'native'}", "--extern", f"horizon_android={library}",
        "-C", "link-arg=-Wl,-rpath,$ORIGIN", "-C", f"link-arg=-Wl,-soname,{LIBRARY}", *key_library(out / "deps"),
        "-o", folder / LIBRARY, start)
    start.unlink()
    return [f"bin/{LIBRARY}", f"deps/{KEYS}"]


def key_library(folder: Path) -> list[str]:
    """Puts the library of thread keys in front of libc, whether or not this link itself names a key."""
    return ["-Z", f"pre-link-arg=-Wl,--no-as-needed,{folder / KEYS},--as-needed"]


def build_tools(target: str, sdk: Path, out: Path) -> None:
    """Writes what the phone's compiler needs besides Rust's own components (launcher/src/rust_toolchain/android.rs):
    musl's loader, and the NDK's start files, compiler runtime and link stubs."""
    out.mkdir(parents=True)
    host, arch = HOSTS[target], target.split("-")[0]
    libraries = musl(host, out.with_name(out.name + ".musl"))
    (out / "musl").mkdir()
    for file in libraries.iterdir():
        shutil.copy2(file, out / "musl" / file.name if file.name.endswith(".so") else out / file.name)
    shutil.rmtree(libraries)
    llvm = compiler(target).parent.parent
    stubs = llvm / "sysroot/usr/lib" / target / str(MIN_SDK)
    for file in [*stubs.glob("*.so"), stubs / "crtbegin_so.o", stubs / "crtend_so.o"]:
        shutil.copy2(file, out / file.name)
    runtime = next(llvm.glob("lib/clang/*/lib/linux"))
    for file in (runtime / f"libclang_rt.builtins-{arch}-android.a", runtime / arch / "libunwind.a"):
        shutil.copy2(file, out / file.name)
    shutil.copy2(sdk / "deps" / KEYS, out / KEYS)


# musl and libgcc as Alpine Linux ships them: what the phone's compiler and its macros link.
ALPINE = "https://dl-cdn.alpinelinux.org/alpine/v3.24/main"
PACKAGES = {
    "aarch64-unknown-linux-musl": {
        "musl-1.2.6-r3": "2e17864102278d9049c3a56f1bceed9e8cf287065617e579325123443daed8a5",
        "libgcc-15.2.0-r5": "369aaa6e9d099a737bad6dd3e6c2fe7bb1547ca26d22b94ee0411228f709b403",
    },
    "x86_64-unknown-linux-musl": {
        "musl-1.2.6-r3": "e142255d0fa397f14318996bc10378093dcc069dc3dd1b6818c8f28a789c21da",
        "libgcc-15.2.0-r5": "393dcd32629f06d7d85409c272d142d0c082772d10b87ef55ee82f47de3be637",
    },
}


def musl(host: str, folder: Path) -> Path:
    """`folder` with musl's loader and libgcc under the names programs look for, and those a linker does."""
    arch = host.split("-")[0]
    names = {f"ld-musl-{arch}.so.1": "libc.so", "libgcc_s.so.1": "libgcc_s.so"}
    if all((folder / name).is_file() for pair in names.items() for name in pair):
        return folder
    folder.mkdir(parents=True, exist_ok=True)
    for package, digest in PACKAGES[host].items():
        with urllib.request.urlopen(f"{ALPINE}/{arch}/{package}.apk") as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"{package} for {arch} is not the pinned file")
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz", ignore_zeros=True) as archive:
            for member in archive:
                name = member.name.rsplit("/", 1)[-1]
                if member.isfile() and name in names:
                    for copy in (name, names[name]):
                        (folder / copy).write_bytes(archive.extractfile(member).read())
                        (folder / copy).chmod(0o755)
    return folder
