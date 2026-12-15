# Download, verify and build Rigzen

## Get a standalone build

Go to [GitHub Releases](https://github.com/zendril/rigzen/releases) and choose a version. Prereleases are labeled. Download the archive for your computer and `SHA256SUMS` from the same release. The examples use v0.1.0.

| Platform | Archive |
| --- | --- |
| Windows x64 | `rigzen-v0.1.0-windows-x64.zip` |
| macOS Apple Silicon | `rigzen-v0.1.0-macos-arm64.tar.gz` |
| macOS Intel | `rigzen-v0.1.0-macos-x64.tar.gz` |
| Linux x64 | `rigzen-v0.1.0-linux-x64.tar.gz` |
| Linux ARM64 | `rigzen-v0.1.0-linux-arm64.tar.gz` |

Each archive includes the executable, README, guides and third-party notices. Builds are unsigned. A checksum tests the archive against the downloaded manifest. It does not authenticate the publisher. If the checks fail, stop before extraction. Follow your OS security policies.

### Windows

Open PowerShell in the download directory.

```powershell
$file = 'rigzen-v0.1.0-windows-x64.zip'
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash
if ((Get-Content -LiteralPath SHA256SUMS) -notcontains "$hash  $file") { throw 'Checksum mismatch' }
Expand-Archive -LiteralPath $file -DestinationPath ./rigzen-build
.\rigzen-build\rigzen.exe summary --demo
```

### macOS and Linux

Use the filename for your computer from the table. Run in a directory containing both downloads. The commands check only the selected archive.

```sh
file=rigzen-v0.1.0-macos-arm64.tar.gz
if command -v sha256sum >/dev/null; then
  actual=$(sha256sum "$file")
else
  actual=$(shasum -a 256 "$file")
fi
test -n "$actual" && grep -Fqx "$actual" SHA256SUMS &&
  mkdir rigzen-build && tar -xzf "$file" -C rigzen-build &&
  ./rigzen-build/rigzen summary --demo
```

Once the demo works, put the executable in its permanent location. Use `rigzen mcp-config --demo` to generate AI client settings. See the [README](../README.md) for TOML configuration and real inputs.

## Build from source

Use stable Rust and Cargo. Windows requires the MSVC toolchain with Visual Studio C++ Build Tools and the Windows SDK. On macOS install Xcode Command Line Tools. Linux packages target GNU userspace and are built on Ubuntu 24.04. The first run may download dependencies. Neither the tests nor the demo need a device.

```sh
cargo test --workspace --locked
cargo build --release --locked --bin rigzen
```

Run `target/release/rigzen` or `target\release\rigzen.exe` with `compare A B --demo`.

## Maintainer workflow

[Build packages](https://github.com/zendril/rigzen/actions/workflows/build.yml) runs on demand or when a tag beginning with `v` is pushed. The workspace version determines the filenames and the tag. A mismatched tag stops the run. Packaging uses Python 3.11 or newer. The standalone app only needs the executable.

1. Update the workspace version and lockfile together. Review the source, dependency notices and release notes. Wait for the offline checks for the chosen commit.
2. Run **Build packages** on main. Leave **Stage a GitHub prerelease draft** unchecked to test the process without creating a release. Use the `verified` artifact for all archives and checksums. Actions artifacts expire after 14 days.
3. To prepare a release, run the workflow on main with the draft option checked or push the matching version tag. Each platform builds with the lockfile, runs release tests, checks the executable version and tries the demo. Missing builds, checksum failures or unexpected files block the draft. A tag push for an already published release skips packaging and drafting. This also covers tags GitHub creates when you publish a draft. Manual builds remain available. An existing release is never overwritten.
4. Review the draft in [Releases](https://github.com/zendril/rigzen/releases). Confirm the commit, all five archives, notices and checksums. Review the generated source archives and scan the unpacked builds for secrets and private data. Keep the prerelease box checked for preview builds. Publish the draft when ready.

Only the draft job has repository write access. It downloads verified artifacts and never runs the packaged executables. If a runner is unavailable, rerun the failed jobs for that commit. If the source changes, start a new build.
