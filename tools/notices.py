#!/usr/bin/env python3
"""Build the release's UTF-8 acknowledgements using Python 3.10+ and Cargo.

Run after the locked build, e.g. python tools/notices.py --target aarch64-apple-darwin
Set CARGO_NET_OFFLINE=true if the registry sources are already cached.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE = re.compile(r"^(?:licen[cs]es?|copying|unlicense|notices?|copyright|patents)(?:[._-]|$)", re.I)


def packages(target):
    data = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
        cwd=ROOT,
    ))
    workspace = set(data["workspace_members"])
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    pending = [i for i in workspace if packages[i]["name"] == "rigzen"]
    if len(pending) != 1:
        raise ValueError("expected one Rigzen package")
    reached = set()
    while pending:
        current = pending.pop()
        if current in reached:
            continue
        reached.add(current)
        for dep in nodes[current]["deps"]:
            if any(edge["kind"] != "dev" for edge in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    return sorted((packages[i] for i in reached - workspace), key=lambda p: (p["name"], p["version"]))


# Reviewed source exceptions. Cargo's published archives omit workspace licenses.
# Match both the upstream repository and the exact .cargo_vcs_info.json revision.
COMPIO = {
    "13d847631b7b43ad00ba9253e22acfc8d49f2664",
    "1ff9aedeaf69939459fa45aef664d0a7eec856a0",
}
OBJC = {
    "b4167b582b2f75f9a1be75495c41b765344fd03c",
    "8d214f5477365ffcbcbb7de058c86ed9a518efb7",
    "d7d2fa23ceaa5e6096c923b081040e5d81b3b9df",
}
MANIFEST_ONLY = {
    "https://github.com/George-Miao/mod_use": "77024c956c8e4b4e90dad9aedc82c1eda0723d65",
    "https://github.com/compio-rs/synchrony": "3996816da25d4f4c68f4a54b5d71186fee9492d3",
}

# Upstream LICENSE, Git blob 13562375ce8845bd1c0219b797ec4e693547e552.
COMPIO_LICENSE = """MIT License

Copyright (c) 2023 Berrysoft

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""

# Upstream LICENSE.md, Git blob 540ae4c81adb5f64a9f61e222b688880da24300e.
OBJC_NOTICE = """# License

The licensing of these crates is a bit complicated:
- The crates `objc2`, `block2`, `objc2-foundation` and `objc2-encode` are
  [currently][#23] licensed under [the MIT license][MIT].
- All other crates are trio-licensed under the [Zlib], [Apache-2.0] or [MIT]
  license, at your option.

Furthermore, the crates are (usually automatically) derived from Apple SDKs,
and that may have implications for licensing, see below for details.

[#23]: https://github.com/madsmtm/objc2/issues/23
[MIT]: https://opensource.org/license/MIT
[Zlib]: https://zlib.net/zlib_license.html
[Apache-2.0]: https://www.apache.org/licenses/LICENSE-2.0


## Apple SDKs

These crates are derived from Apple SDKs shipped with Xcode. You can obtain a
copy of the Xcode license at:

https://www.apple.com/legal/sla/docs/xcode.pdf

Or by typing `xcodebuild -license` in your terminal.

From reading the license, it is unclear whether distributing derived works
such as these crates are allowed?

But in any case, to practically use these crates, you will have to link, and
that only works when you have the correct Xcode SDK available to provide the
required `.tbd` files, which is why we choose to still use the normal SPDX
identifiers in the crates (Xcode is required to use the crates, and when using
Xcode you have already agreed to the Xcode license).
"""


def upstream(package, root):
    label = f"{package['name']} {package['version']}"
    repo = package["repository"]
    git_info = root / ".cargo_vcs_info.json"
    if package["license"] != "MIT" or not git_info.is_file():
        raise ValueError(f"{label}: missing license text")
    rev = json.loads(git_info.read_bytes())["git"]["sha1"]
    url = f"{repo}/blob/{rev}"
    if repo == "https://github.com/compio-rs/compio" and rev in COMPIO:
        return [(f"{url}/LICENSE", COMPIO_LICENSE)]
    if repo == "https://github.com/madsmtm/objc2" and rev in OBJC:
        notices = [(f"{url}/LICENSE.md", OBJC_NOTICE)]
    elif repo in MANIFEST_ONLY and rev == MANIFEST_ONLY[repo]:
        notices = [(f"{url}/Cargo.toml", 'license = "MIT"')]
    else:
        raise ValueError(f"{label}: unreviewed missing license text")
    # The repositories declare MIT, without a copyright line to reproduce.
    print(f"Review: {label} declares MIT without a separate copyright notice.", file=sys.stderr)
    grant = COMPIO_LICENSE[COMPIO_LICENSE.index("Permission is hereby granted"):]
    notices.append(("Standard MIT terms (no copyright notice supplied)", grant))
    return notices


def documents(package, target):
    root = Path(package["manifest_path"]).resolve().parent
    files = {p for p in root.rglob("*") if NOTICE.match(p.name) and p.is_file()}
    declared = package["license_file"]
    if declared:
        files.add((root / declared).resolve())
    if not any(p.parent == root and p.name.lower().startswith(("licen", "copying", "unlicense"))
               for p in files) and not declared:
        yield from upstream(package, root)
    for path in sorted(files, key=lambda p: p.as_posix()):
        relative = path.resolve().relative_to(root).as_posix()
        yield relative, path.read_text(encoding="utf-8-sig")

    # hidapi's macOS build compiles the bundled C implementation. Keep the
    # original source copyright blocks as well as every license alternative.
    if package["name"] == "hidapi" and target.endswith("-apple-darwin"):
        for source in ("mac/hid.c", "mac/hidapi_darwin.h", "hidapi/hidapi.h"):
            path = f"etc/hidapi/{source}"
            header, end, _ = (root / path).read_text(encoding="utf-8").partition("*/")
            if not header.startswith("/*") or not end or "Copyright" not in header:
                raise ValueError("review updated HIDAPI headers")
            yield f"{path} (header)", header + end


def render(target):
    dependencies = packages(target)
    if not dependencies:
        raise ValueError("no dependencies resolved")
    lines = [
        "Rigzen third-party notices",
        f"Target: {target}",
        f"Cargo packages: {len(dependencies)}",
        "",
        "This inventory includes transitive and build dependencies. Some components",
        "and alternative licenses in these source packages may not apply to the binary.",
        "Identical texts share a numbered entry below.",
    ]
    texts = {}
    for package in dependencies:
        name, version = package["name"], package["version"]
        if package["source"] != REGISTRY:
            raise ValueError(f"{name}: review non-crates.io source")
        spdx = package["license"]
        if not spdx:
            raise ValueError(f"{name}: missing SPDX expression")
        # Older Cargo manifests use '/' to express a license choice.
        lines.extend(["", f"{name} {version}", "SPDX: " + spdx.replace("/", " OR "),
                      f"Source: https://crates.io/crates/{name}/{version}"])
        repo = package["repository"]
        if repo:
            url = urlsplit(repo)
            if url.scheme != "https" or not url.hostname or url.username or url.query or url.fragment:
                raise ValueError(f"{name}: review repository URL")
            lines.append(f"Repository: {repo}")
        for source, body in documents(package, target):
            body = body.strip("\n")
            if not body.strip() or "\x00" in body:
                raise ValueError(f"{name}: invalid notice")
            number = texts.setdefault(body, len(texts) + 1)
            lines.append(f"  [{number}] {source}")
    lines.extend(["", "License and notice texts"])
    for body, number in texts.items():
        lines.extend(["", f"==================== [{number}] ====================", body])
    return "\n".join(lines) + "\n", len(dependencies), len(texts)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, help="Rust target triple used for the release")
    parser.add_argument("--output", type=Path, default=Path("THIRD-PARTY-NOTICES.txt"))
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9_]+(-[A-Za-z0-9_]+){2,}", args.target):
        parser.error("expected a target triple")
    try:
        text, count, distinct = render(args.target)
        args.output.write_bytes(text.encode("utf-8"))
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Cannot generate notices: {error}\n")
    print(f"{args.target}: {count} packages, {distinct} distinct notice texts")


if __name__ == "__main__":
    main()
