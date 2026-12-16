"""Build, inspect and collect Rigzen release archives. Python 3.11+, standard library."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tarfile
import tomllib
import zipfile

# These are the only companion files that may ship. Never sweep the checkout.
DOCS = ("README.md", "docs/build.md", "docs/recipes.md", "docs/qc.md",
        "docs/qc-usb.md", "docs/h90.md", "docs/roadmap.md", "docs/profiles.md", "docs/source.md",
        "docs/install.md")
NOTICES = "THIRD-PARTY-NOTICES.txt"
PLATFORMS = {
    "windows-x64": ("windows-latest", "x86_64-pc-windows-msvc", "Windows x64"),
    "macos-arm64": ("macos-15", "aarch64-apple-darwin", "macOS Apple Silicon"),
    "macos-x64": ("macos-15-intel", "x86_64-apple-darwin", "macOS Intel"),
    "linux-x64": ("ubuntu-24.04", "x86_64-unknown-linux-gnu", "Linux x64"),
    "linux-arm64": ("ubuntu-24.04-arm", "aarch64-unknown-linux-gnu", "Linux ARM64"),
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def version():
    manifest = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))
    value = manifest["workspace"]["package"]["version"]
    require(re.fullmatch(r"\d+\.\d+\.\d+(?:-[\w.-]+)?", value), "Invalid release version")
    return value


def plan(ref):
    tag = "v" + version()
    if ref.startswith("refs/tags/"):
        require(ref == "refs/tags/" + tag, "Tag does not match the workspace version")
    matrix = [{"platform": key, "runner": runner, "target": target}
              for key, (runner, target, _) in PLATFORMS.items()]
    print("tag=" + tag)
    print("matrix=" + json.dumps({"include": matrix}, separators=(",", ":")))


def remap():
    # Keep the build host's directory names out of rustc source locations.
    home = Path.home()
    roots = [(home, "/build/home"),
             (Path(os.environ.get("CARGO_HOME", home / ".cargo")), "/build/cargo"),
             (Path(os.environ.get("RUSTUP_HOME", home / ".rustup")), "/build/rustup"),
             (Path.cwd(), "/build/src")]
    flags = [f"--remap-path-prefix={src}={dst}" for src, dst in roots]
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
        env.write("CARGO_ENCODED_RUSTFLAGS=" + "\x1f".join(flags) + "\n")


def executable(platform):
    return "rigzen.exe" if platform.startswith("windows-") else "rigzen"


def filename(platform):
    ext = ".zip" if platform.startswith("windows-") else ".tar.gz"
    return f"rigzen-v{version()}-{platform}{ext}"


def checksum(path):
    with path.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    return f"{digest}  {path.name}\n"


def pack(platform):
    target = PLATFORMS[platform][1]
    exe = executable(platform)
    binary = Path("target", target, "release", exe)
    require(subprocess.check_output([binary, "--version"], text=True).strip()
            == f"rigzen {version()}", "Binary version mismatch")
    demo = json.loads(subprocess.check_output([binary, "compare", "A", "B", "--demo"]))
    require(len(demo["changes"]) == 1, "Demo check failed")
    files = {exe: binary, NOTICES: Path("target", NOTICES)}
    files.update({name: Path(name) for name in DOCS})
    for name, path in files.items():
        require(path.is_file() and not path.is_symlink() and path.stat().st_size > 0,
                f"Missing or invalid input {name}")
    out = Path("dist")
    out.mkdir(exist_ok=True)
    archive = out / filename(platform)
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as z:
            for name, path in files.items():
                z.write(path, name)
    else:
        # Do not record the build user/group in the tar headers.
        def clean(member):
            member.uid = member.gid = member.mtime = 0
            member.uname = member.gname = ""
            member.mode = 0o755 if member.name == exe else 0o644
            return member

        with tarfile.open(archive, "x:gz", format=tarfile.USTAR_FORMAT) as tar:
            for name, path in files.items():
                tar.add(path, name, recursive=False, filter=clean)
    Path(str(archive) + ".sha256").write_text(checksum(archive), encoding="ascii", newline="\n")


def contents(path, platform):
    """Inspect entries by name without extracting archive-supplied paths."""
    exe = executable(platform)
    allowed = sorted([exe, NOTICES, *DOCS])
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as z:
            require(sorted(z.namelist()) == allowed, "Unexpected ZIP contents")
            for item in z.infolist():
                kind = stat.S_IFMT(item.external_attr >> 16)
                require(kind in (0, stat.S_IFREG) and 0 < item.file_size < 64 << 20,
                        "Invalid ZIP member")
            return {name: z.read(name) for name in allowed}
    with tarfile.open(path, "r:gz") as tar:
        require(sorted(tar.getnames()) == allowed, "Unexpected tar contents")
        for item in tar:
            require(item.isreg() and 0 < item.size < 64 << 20, "Invalid tar member")
        require(tar.getmember(exe).mode & 0o111, "Missing executable bit")
        return {name: tar.extractfile(name).read() for name in allowed}


def collect(source=Path("artifacts"), out=Path("release")):
    require({p.name for p in source.iterdir()} == set(PLATFORMS), "Incomplete build matrix")
    archives = []
    sums = []
    for platform in PLATFORMS:
        folder = source / platform
        archive = folder / filename(platform)
        sidecar = folder / (archive.name + ".sha256")
        require(set(folder.iterdir()) == {archive, sidecar}, "Unexpected artifact files")
        require(sidecar.read_text(encoding="ascii") == checksum(archive), "Checksum mismatch")
        files = contents(archive, platform)
        for name in DOCS:
            require(files[name].replace(b"\r\n", b"\n") ==
                    Path(name).read_bytes().replace(b"\r\n", b"\n"), f"Unexpected {name}")
        # Check paths even inside binaries, where normal text-based scans may skip them.
        for data in files.values():
            for marker in ("\\Users\\", "/Users/", "/home/runner/", "\\actions-runner\\"):
                require(all(marker.encode(encoding) not in data for encoding in ("utf-8", "utf-16le")),
                        f"Build profile path in {platform}")
        sums.append(checksum(archive))
        archives.append(archive)
    out.mkdir()
    for archive in archives:
        shutil.copyfile(archive, out / archive.name)
    (out / "SHA256SUMS").write_text("".join(sums), encoding="ascii", newline="\n")
    print(f"Verified {len(archives)} archives for v{version()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("plan")
    commands.add_parser("remap")
    commands.add_parser("pack").add_argument("platform", choices=PLATFORMS)
    commands.add_parser("collect")
    args = parser.parse_args()
    if args.command == "plan":
        plan(os.getenv("GITHUB_REF", ""))
    elif args.command == "remap":
        remap()
    elif args.command == "pack":
        pack(args.platform)
    else:
        collect()
