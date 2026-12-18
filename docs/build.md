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

Once the demo works, put the executable in its permanent location. Use `rigzen mcp-config --demo` to generate AI client settings. Development builds also include a [standalone collection walkthrough](install.md#try-the-synthetic-collection) and a read-only server configured with `rigzen source mcp-config sample/collection.json --preset split`. See the [README](../README.md) for TOML configuration and real inputs.

## Build from source

Use stable Rust and Cargo. Windows requires the MSVC toolchain with Visual Studio C++ Build Tools and the Windows SDK. On macOS install Xcode Command Line Tools. Linux packages target GNU userspace and are built on Ubuntu 24.04. The first run may download dependencies. Neither the tests nor the demo need a device.

```sh
cargo test --workspace --locked
cargo build --release --locked --bin rigzen
```

Run `target/release/rigzen` or `target\release\rigzen.exe` with `compare A B --demo`.

## Test the standalone executable

Run these checks from the workspace root on Windows, macOS or Linux. The Rust workspace tests cover release packaging, license notices, editor mappings, firmware checks and DI preparation. They use local fixtures without contacting vendors or opening hardware. The `cargo xtask` alias runs the development tools with the workspace lockfile. To work offline after fetching the dependencies, set `CARGO_NET_OFFLINE=true`.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --bin rigzen
cargo xtask smoke
```

The last command copies only the debug executable to a temporary folder with spaces in its name. It checks the version, demo, example source files, both simulated H90 selections and QC scene paths, then regenerates the installation and checks every output. It also checks the [collection summary](install.md#find-missing-support-across-a-collection), composes both programs, applies a short YAML variation, and adds it to a separate library. One role shares the existing program and the other receives a new logical slot. A local MCP session checks the read-only tool list and compares the selected reconstruction, isolated sources and variation preview against the CLI. These checks use no device access.

## Maintainer workflow

[Build packages](https://github.com/zendril/rigzen/actions/workflows/build.yml) runs on demand or when a tag beginning with `v` is pushed. The workspace version determines the filenames and the tag. A mismatched tag stops the run. Packaging uses Cargo and the same stable Rust toolchain. Only the Rigzen executable is needed to run the app.

Run `cargo xtask plan` to see the tag and target matrix. The package job uses `cargo xtask remap` to keep build paths private. After a local release build with `--target`, run `cargo xtask notices --target TARGET` and `cargo xtask pack PLATFORM` on the matching host. Substitute the target triple and platform from the matrix. The notices come from Rigzen's normal and build dependencies. The archive and checksum go into `dist/`. The separate `cargo xtask collect` command checks all five `artifacts/PLATFORM/` directories before staging `release/`. It never runs downloaded executables.

1. Update the workspace version and lockfile together. Review the source, dependency notices and release notes. Wait for the offline checks for the chosen commit.
2. Run **Build packages** on main. Leave **Stage a GitHub prerelease draft** unchecked to test the process without creating a release. Use the `verified` artifact for all archives and checksums. Actions artifacts expire after 14 days.
3. To prepare a release, run the workflow on main with the draft option checked or push the matching version tag. Each platform builds with the lockfile and runs release tests. Before staging a package, the runner compares every archive member against the local build and runs the [standalone checks](#test-the-standalone-executable) on the archived executable in an empty directory. Missing builds, failed checks, checksum failures or unexpected files block the draft. A tag push for an already published release skips packaging and drafting. This also covers tags GitHub creates when you publish a draft. Manual builds remain available. An existing release is never overwritten.
4. Review the draft in [Releases](https://github.com/zendril/rigzen/releases). Confirm the commit, all five archives, notices and checksums. Review the generated source archives and scan the unpacked builds for secrets and private data. Keep the prerelease box checked for preview builds. Publish the draft when ready.

Only the draft job has repository write access. It downloads verified artifacts and never runs the packaged executables. If a runner is unavailable, rerun the failed jobs for that commit. If the source changes, start a new build.
