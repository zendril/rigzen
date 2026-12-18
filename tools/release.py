"""Build, inspect and collect Rigzen release archives. Python 3.11+, standard library."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import posixpath
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

# These are the only companion files that may ship. Never sweep the checkout.
DOCS = ("README.md", "docs/qc-catalog.md", "docs/build.md", "docs/recipes.md", "docs/qc.md",
        "docs/qc-usb.md", "docs/h90.md", "docs/roadmap.md", "docs/profiles.md", "docs/source.md",
        "docs/install.md", "docs/tone-parameters.md")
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


def check_rehearsal(report):
    require(report["offline_only"] is True and report["device_access"] is False
            and report["hardware_ready"] is False, "Expected an offline rehearsal")
    sim = report["simulation"]
    require(sim["complete"] is True and sim["initial_qc_presets"] == 0
            and sim["initial_h90_programs"] == 0 and sim["qc_creates"] == 1
            and sim["h90_imports"] == 2 and sim["hardware_acceptance_passed"] is False,
            "Incomplete example installation")
    preset = report["qc"]["split"]
    path = preset["signal_path"]
    require(preset["verified_after_all_creates"] is True and path["status"] == "traced"
            and set(path["scenes"]) == set("ABCDEFGH")
            and path["branch_a"] and path["branch_b"], "Incomplete QC trace")
    roles = preset["pairings"]
    load, manual = roles["on_preset_load"], roles["manual"]
    require(roles["verified_on_device"] is False
            and load["program_change"] == 0 and load["slot"] == 1 and load["scene"] == "A"
            and manual["scene"] == "F" and manual["slot_before_manual_selection"] == 1
            and manual["selection"] == "manual" and manual["slot"] == 12
            and load["recalled_program_matches"] is True and manual["recalled_program_matches"] is True,
            "Incorrect Program Change or manual pairing")


def check_mcp(run, config, binary, index, expected, files, change, preview):
    args = config["args"]
    require(Path(config["command"]).samefile(binary) and len(args) == 4
            and args[:2] == ["source", "mcp"] and Path(args[2]).samefile(index)
            and args[3] == "--preset=split", "Generated MCP configuration mismatch")
    requests = [
        {"id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "release-check", "version": "1"}}},
        {"method": "notifications/initialized"},
        {"id": 2, "method": "tools/list"},
        {"id": 3, "method": "tools/call", "params": {"name": "inspect_rig", "arguments": {
            "compact": True, "rehearse_installation": True, "isolate_source": True}}},
        {"id": 4, "method": "tools/call", "params": {"name": "inspect_rig", "arguments": {
            "variation_yaml": change}}},
    ]
    data = "".join(json.dumps({"jsonrpc": "2.0", **msg}) + "\n" for msg in requests)
    replies = [json.loads(line) for line in run(*args, data=data.encode()).splitlines()]
    by_id = {msg["id"]: msg["result"] for msg in replies}
    require(len(replies) == 4 and set(by_id) == {1, 2, 3, 4}
            and by_id[1]["serverInfo"]["version"] == version(), "Invalid MCP session")
    tools = by_id[2]["tools"]
    require({"inspect_rig", "draft_recipe", "plan_changes"} <= {t["name"] for t in tools}
            and all(t["annotations"]["readOnlyHint"] is True
                    and t["annotations"]["destructiveHint"] is False
                    and t["annotations"]["openWorldHint"] is False for t in tools),
            "Unexpected MCP tools or permissions")
    require(by_id[3]["isError"] is False, "MCP inspection failed")
    source = by_id[3]["structuredContent"]["source"]
    require(source["installation"] == expected and source["isolation"]["files"] == files,
            "CLI and MCP reconstruction disagree")
    require(by_id[4]["isError"] is False and by_id[4]["structuredContent"] == preview,
            "CLI and MCP variation previews disagree")


def check_authoring(run, cli, work, index, compiled):
    """Exercise data registries, PC 0, both program roles and isolated additions."""
    coverage = cli("source", "capabilities", index, "--collection", "--summary")
    require(coverage["device_write_allowed"] is False and coverage["h90"]["blocked_creations"] == [12]
            and coverage["qc"]["presets"]["split"]["blocked_h90_creations"] == {"manual": 12},
            "Lost the unsupported manual creation route")
    base = index.parent
    scene = b"format: rigzen.variation\nversion: 1\nqc: {name: Solo, extract_scene: C}\n"
    (work / "scene.yaml").write_bytes(scene)
    extract = ["source", "vary", base / "qc.json", "scene.yaml"]
    scene_review = cli(*extract, "--preview")
    run(*extract, "--out", "solo.yaml")
    single = cli("source", "compile", "solo.yaml")["qc"]
    original = compiled["qc"]
    require(scene_review["result_sha256"] == cli("source", "check", "solo.yaml")["definition_sha256"]
            and single["rows"][0]["cells"][1]["bypass"] == {"shared": True}
            and single["rows"][2]["cells"][2]["model"]["parameters"][1]["values"] == {"shared": True}
            and single["rows"][3]["cells"][3]["model"]["parameters"][1]["values"] == {"shared": False}
            and all(s == original["scenes"]["C"] for s in single["scenes"].values())
            and single["midi"] == original["midi"] and single["midi"]["on_load"]
            and single["stomps"] == original["stomps"],
            "Scene extraction lost a discrete setting, assignment or PC zero")
    run("source", "compose", "--qc", base / "qc.json", "--h90", base / "first.json",
        "--manual-h90", base / "second.json", "--on-load-slot", "1", "--channel", "6",
        "--first-pc", "0", "--manual-slot", "12", "--manual-scene", "F", "--out", "paired.yaml")
    require(compiled == cli("source", "compile", "paired.yaml"), "Composition mismatch")
    change = """format: rigzen.variation
version: 1
qc:
  name: Afternoon
  blocks:
    R1C2:
      id: 46
      controls: {GAIN: {E: 4.5}}
h90:
  performance:
    A.diff.expression: {start: 0.75, end: 0.125}
    A.mmix.midi_cc: {cc: 21, start: 0.25, end: 0.5}
"""
    (work / "change.yaml").write_bytes(change.encode())
    vary = ["source", "vary", index, "change.yaml", "--preset", "split"]
    preview = cli(*vary, "--preview")
    run(*vary, "--out", "afternoon.yaml")
    require(preview["pairings_preserved"] and preview["dependencies_preserved"]
            and preview["device_write_allowed"] is False
            and preview["yaml_sha256"] == hashlib.sha256((work / "afternoon.yaml").read_bytes()).hexdigest(),
            "Variation preview does not match the exported source")
    add = ["source", "add", index, "afternoon.yaml", "--key", "late", "--on-load-slot", "2"]
    review = cli(*add)
    result = cli(*add, "--review-id", review["review_id"], "--out", "library")
    require(result == cli(*add, "--verify", "library") and result["file_readback_verified"]
            and result["programs"]["2"]["action"] == "add"
            and result["programs"]["12"]["action"] == "share"
            and result["pairings"]["program_change"] == 1
            and cli("source", "collection", "library/collection.json", "--preset", "split") == compiled,
            "Adding a variation changed an original sound or role")
    return change, preview


def smoke(binary):
    """Use a local build only. Both commands and working directories are private to this test."""
    binary = binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="rigzen standalone ") as temp:
        work = Path(temp)
        # Exercise the executable alone, including paths with spaces.
        exe = work / binary.name
        shutil.copyfile(binary, exe)
        exe.chmod(0o755)

        def run(*args, data=b""):
            return subprocess.check_output([exe, *args], input=data, cwd=work, timeout=60)

        def cli(*args):
            return json.loads(run(*args))

        require(run("--version").decode().strip() == f"rigzen {version()}", "Binary version mismatch")
        require(len(cli("compare", "A", "B", "--demo")["changes"]) == 1, "Demo check failed")
        index = work / "sample" / "collection.json"
        example = cli("source", "example", "--out", "sample")
        require(example == cli("source", "example", "--verify", "sample")
                and example["file_readback_verified"] is True and len(example["files"]) == 4,
                "Example source readback failed")
        run("source", "yaml", "--example", "--out", "standalone.yaml")
        compiled = cli("source", "compile", "standalone.yaml")
        require(compiled == cli("source", "collection", index, "--preset", "split"),
                "Standalone YAML lost settings or a program role")
        sheets = cli("source", "yaml", index, "--collection", "--out", "editable")
        plain = cli("source", "compile", "editable/collection.json", "--collection", "--out", "compiled")
        require(sheets["file_readback_verified"] and plain["file_readback_verified"]
                and plain["collection_sha256"] == sheets["original_collection_sha256"],
                "Collection conversion failed")
        rehearse = ["source", "install", "rehearse", index]
        report = cli(*rehearse, "--collection", "--out", "result")
        require(report == cli(*rehearse, "--collection", "--verify", "result"),
                "Rehearsal readback failed")
        check_rehearsal(report)
        selected = cli(*rehearse, "--preset", "split")
        config = cli("source", "mcp-config", index, "--preset", "split")["mcpServers"]["rigzen"]
        change, preview = check_authoring(run, cli, work, index, compiled)
        check_mcp(run, config, exe, index, selected, example["files"], change, preview)
        require(example == cli("source", "example", "--verify", "sample"),
                "Example changed after inspection")
        print("Verified standalone CLI, example, authoring, rehearsal and read-only MCP")


def check_doc_links(members):
    """Resolve inline file links against the archive, even on Windows."""
    for name in DOCS:
        body = members[name].decode("utf-8")
        for link in re.findall(r"\]\(([^\s()]+)\)", body):
            target = link.partition("#")[0]
            if not target or target.startswith(("https://", "http://", "mailto:")):
                continue
            resolved = posixpath.normpath(posixpath.join(posixpath.dirname(name), target))
            require(resolved in members, f"Unpackaged link in {name}: {target}")


def pack(platform):
    target = PLATFORMS[platform][1]
    exe = executable(platform)
    binary = Path("target", target, "release", exe)
    files = {exe: binary, NOTICES: Path("target", NOTICES)}
    files.update({name: Path(name) for name in DOCS})
    for name, path in files.items():
        require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size < 64 << 20,
                f"Missing or invalid input {name}")
    out = Path("dist")
    out.mkdir(exist_ok=True)
    archive = out / filename(platform)
    sidecar = out / (archive.name + ".sha256")
    require(not any(p.exists() or p.is_symlink() for p in (archive, sidecar)),
            "Existing package or checksum")
    with tempfile.TemporaryDirectory() as temp:
        candidate = Path(temp) / archive.name
        write_archive(candidate, files, exe)
        members = contents(candidate, platform)
        for name, path in files.items():
            require(members[name] == path.read_bytes(), f"Archive differs from build for {name}")
        check_doc_links(members)
        # Only pack runs bytes checked against this job's local build. Never
        # execute downloaded artifacts in collect or in the draft job.
        local = Path(temp) / exe
        local.write_bytes(members[exe])
        smoke(local)
        with candidate.open("rb") as source, archive.open("xb") as dest:
            shutil.copyfileobj(source, dest)
        require(checksum(candidate) == checksum(archive), "Package changed after verification")
        with sidecar.open("x", encoding="ascii", newline="\n") as output:
            output.write(checksum(archive))


def write_archive(archive, files, exe):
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
        check_doc_links(files)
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
    commands.add_parser("smoke")
    commands.add_parser("pack").add_argument("platform", choices=PLATFORMS)
    commands.add_parser("collect")
    args = parser.parse_args()
    if args.command == "plan":
        plan(os.getenv("GITHUB_REF", ""))
    elif args.command == "remap":
        remap()
    elif args.command == "smoke":
        smoke(Path("target", "debug", "rigzen.exe" if os.name == "nt" else "rigzen"))
    elif args.command == "pack":
        pack(args.platform)
    else:
        collect()
