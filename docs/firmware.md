# Firmware watch

[The release catalog](firmware.toml) records public announcements, a fingerprint of the notes and a short Rigzen review for each version. A catalog entry means we have seen the announcement. Check the [roadmap](roadmap.md#firmware-compatibility-and-rig-migration) for verification status.

## What the watch covers

| Device | Public source | What to review first |
| --- | --- | --- |
| Full-size Quad Cortex | [Neural DSP updates](https://neuraldsp.com/quad-cortex-updates), CorOS releases on the current index since 4.1.0 | The live session checks for 4.1.0. [4.1.1](https://neuraldsp.com/quad-cortex-updates/coros-4-1-1-is-now-available) fixes recall issues. [4.2.0](https://neuraldsp.com/quad-cortex-updates/coros-and-quad-cortex-control-4-2-0-are-now-available) adds relative MIDI CC and more direct block controls. Check whether these can replace multi-step edits without losing verification or recovery. |
| Eventide H90 | [Eventide staff announcements](https://www.eventideaudio.com/forums/forum/products/stompboxes/) on the first Stompboxes page | [2.0.4 public beta](https://www.eventideaudio.com/forums/topic/h90-public-beta-2-0-4-usb-audio/) adds USB audio. Evaluate whether a direct measurement path simplifies routing. Check program files and assignments independently. |

The watch reads release text, ignoring site decoration, forum replies and whitespace. An edited announcement can warrant a fresh review. The same version moving from beta to stable gets a separate entry. Changes to images or a link target alone can go undetected.

The public indexes can miss releases, especially an [update available only through Eventide Control](https://www.eventideaudio.com/forums/topic/v1-9-11-release-notes/). Treat missing data as unknown. An editor version, a manual revision and an embedded algorithm version are separate from pedal firmware. The watch never connects to an editor, an account at a vendor or a device.

## Preview or file an issue

From the workspace root, run the [firmware checker](../xtask/src/firmware.rs) with stable Rust and `curl` on your PATH. Both commands preview public release notes without creating issues. The second selects one release even if its notes already match the catalog.

```sh
cargo xtask firmware
cargo xtask firmware --review qc/4.2.0
```

For an offline check, run `cargo test --locked -p xtask firmware`. The tests use synthetic pages, mock issue responses and disposable Git repositories. They also run under `cargo test --locked --workspace`.

Once on `main`, [Firmware watch](../.github/workflows/firmware.yml) runs daily at 13:23 UTC in `zendril/rigzen`. Enable Actions and Issues and allow the workflow's `issues: write` permission. The scheduled run uses `cargo xtask firmware --publish` and the GitHub CLI to assign and mention the repository owner in one issue per new or revised announcement. GitHub notification settings determine delivery. The initial catalog avoids a burst of historical issues.

In **Actions → Firmware watch → Run workflow**, choose `main`. Leave **publish** off for a preview. To start a review now, enter `qc/4.2.0` or `h90/2.0.4-beta` in **review** and enable **publish**. Leave **review** empty to check all changes.

The checker recognizes its marker in open and closed GitHub Actions issues, including renamed issues. Keep the marker intact. A normal repeat run skips either state. A manual selection can retry research on an open issue. Check for an existing draft before retrying. To revisit a closed issue, reopen it first.

If a source is unreadable or has no recognized releases, the run fails visibly. The other device can still produce issues. Check both indexes and the parser before retrying. Check the Actions tab after extended inactivity because [GitHub can disable scheduled workflows](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule) in public repositories.

## Optional Codex draft PR

Alerts work without an OpenAI key. To enable automated research, configure the following in the repository.

1. Save a dedicated OpenAI API key as the Actions **secret** `OPENAI_API_KEY`. API usage can incur charges.
2. Allow [GitHub Actions to create pull requests](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/enabling-features-for-your-repository/managing-github-actions-settings-for-a-repository#preventing-github-actions-from-creating-or-approving-pull-requests) and permit the pinned [Codex action](https://github.com/openai/codex-action).
3. Set the Actions **variable** `RIGZEN_FIRMWARE_CODEX` to `true`. Remove it to stop research and keep alerts.

Research runs in the same workflow because [issues created by the workflow token do not trigger another issue workflow](https://docs.github.com/en/actions/concepts/security/github_token#when-github_token-triggers-workflow-runs). The job fetches the notes again, checks their hashes and gives Codex the public text and repository. Issue descriptions, comments and arbitrary URLs cannot start a job. Treat vendor text as untrusted evidence.

Codex has read-only repository permissions on GitHub. It proposes one patch for the run. A separate runner checks formatting, Clippy and all Rust workspace tests. Both the verifier and the writer run `cargo xtask firmware-patch` from the trusted base checkout. The command validates the patch in a temporary Git index and checks each selected URL and fingerprint against the proposed catalog. It accepts only the catalog, Markdown under `docs/` and Rust source or test files in the two crates.

The writer compares the staged tree with the verified tree without checking out or running the proposal. It pushes a new `codex/` branch and opens a draft linked to the issues. A maintainer reviews it, approves any pending CI runs and decides what to merge. If research or verification fails, the issues remain available for follow-up.

## Review a release

1. **Compatibility.** Check device family, firmware and native format independently. Trace QC grid, HID, model, scene and MIDI handling or H90 program, playlist, assignment and SysEx handling. Document the old and new behavior and unknowns. Keep unsupported live operations blocked.
2. **Simpler workflows.** Show the steps saved and how to select the capability on verified versions. Keep the previous path for older rigs. Test both paths in `rigzen-core` with identical CLI and read-only MCP validation.
3. **Migration.** Decide whether the native format or Rigzen schema actually changed. For example, [Eventide's older release notes](https://www.eventideaudio.com/forums/topic/h90-software-latest-2/) describe splitting one control into two. Explain defaults and unresolved settings. Plan against a specific target version, preserve originals and verify rebuilt files and shared references with synthetic fixtures. Block ambiguous or lossy conversions.
4. **Evidence.** Update the matching table in `firmware.toml` with the canonical URL, checker digest and concise findings. Use a `-beta` suffix for public betas. Cite the vendor and distinguish verified code behavior from checks requiring separately authorized hardware or listening. A documentation-only draft is appropriate if the notes cannot establish an encoding. Never include private inputs or infer saved state from a working snapshot.
