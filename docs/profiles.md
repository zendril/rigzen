# Plan a tone from private captures

Rig profiles are available in the 0.2 development builds. The public v0.1.0 prerelease can produce the captures used here. Use a 0.2 build to open them as folders or create a profile.

## Start with a folder

Work in a private directory containing existing [QC](qc-usb.md) and [H90](h90.md) capture folders. The following commands work offline, including on Linux.

```sh
rigzen verify qc-main
rigzen verify h90-list
rigzen summary --qc qc-main --h90 h90-list --slot 6
rigzen compare A B --qc qc-main
```

A QC folder contains a working grid. Rigzen restores the captured active scene, dirty flag and firmware to the report. Even a clear dirty flag leaves the saved QC file unknown.

A working-only H90 folder supplies a playlist and the active controls. A full playlist capture also contains 99 saved files. With the latter, `--slot` selects the **saved** program for inspection and recipes. Omit it to choose the saved file at the working position. The working controls remain separate under `sysex.working` in `inspect`. An edit marker of 1 suggests unsaved edits. A missing marker or identical labels cannot establish that all settings match.

Use either folders or loose files in a command. Profiles stand alone.

## Create a private profile

Use the real channel, offset and slot for your rig. These example numbers are illustrative. From the folder containing the captures, run the following command.

```sh
rigzen profile --qc qc-main --qc qc-other --h90 h90-list --slot 6 --channel 4 --first-pc 0 --protect-qc 0,1 --protect-h90 10,12 --out stage.json
```

| Option | Meaning |
| --- | --- |
| `--qc` | First capture is the recipe and comparison target. Repeat for other presets that might use the same program. A profile requires at least one capture and accepts up to 32 QC inputs in total. |
| `--reference-qc` | Optional older QC binary export (`.pb`). Repeat to add protected historical dependencies. Each file is pinned by SHA-256 and must differ from the other references and captured grids. |
| `--h90` and `--slot` | Full playlist capture and explicit saved position from 1 to 99. |
| `--channel` and `--first-pc` | MIDI channel 1 to 16 and the raw program number 0 to 127 selecting position 1 under a linear mapping. Custom maps require independent review. |
| `--protect-qc` | Optional zero-based positions 0 to 255 across the supplied setlists. Read-only entries are also protected. |
| `--protect-h90` | Optional displayed positions 1 to 99. All slots sharing a protected program inherit protection. A predicted reference from a protected QC preset also flags that H90 program. |
| `--qc-device` and `--h90-device` | Optional local aliases. The aliases cannot prove the identities of physical devices. |
| `--out` | A new private JSON file under an existing directory. No existing file is replaced. |

A profile stores paths, aliases, mapping, protected positions, selected slot and input hashes. Captures under the profile's parent use relative paths so you can move the directory together. Other references use absolute paths. Only load profiles you trust. Keep the profile, generated client settings and captures outside public version control.

### Include a historical export

```sh
rigzen profile --qc qc-main --reference-qc earlier.pb --h90 h90-list --slot 6 --channel 4 --first-pc 0 --out review.json
rigzen links --profile review.json
```

Historical files follow all captures in the QC index order. The links report lists their indices under `historical_qc_indices`. Each adds possible dependencies and protects matching H90 programs. Only the first working capture can be the QC recipe target. Rigzen leaves the historical position, active scene, read-only and dirty flags unspecified. Replacing a reference invalidates the profile even when its name stays the same.

## Review before drafting

```sh
rigzen summary --profile stage.json
rigzen links --profile stage.json
rigzen compare A B --profile stage.json
rigzen recipe --profile stage.json --scene B --out lead.yaml
rigzen plan lead.yaml --profile stage.json
```

Read `captures.warnings` first. Review [`h90_comparison`](h90.md#compare-working-and-saved-controls) for gaps or changed values before planning against a saved file. The `links` report groups references by native program identity and includes all its playlist aliases. `qc_index` is zero-based, with captures first and references last. `active_scene_at_capture` identifies the observed scene. The MIDI analysis predicts preset-load behavior only. It cannot establish what happens when switching scenes. Missing presets, other MIDI traffic and custom routing may hide additional dependencies. A clear protection flag is never permission to overwrite a program.

Use a scene with supported controls. Edit only `value` fields in the [recipe](recipes.md) and run `plan` again. For a supported saved H90 effect, choose `--block A` or `--block B` instead of `--scene`. Protected programs can be previewed. Capture-bound plans cannot be rendered as loose files or sent to hardware.

For an AI assistant, generate local settings with `rigzen mcp-config --profile stage.json`. The read-only server loads the profile once at startup. Ask it to inspect the rig, call `inspect_links` with an empty argument object, and review unresolved routes before planning. Restart the server to see a new capture. Preset labels and control data can reach the AI provider.

## When evidence changes

Rigzen verifies file checksums, redecodes the captured bytes and checks the report against them. Full H90 captures require matching native IDs and titles at all 99 positions. Aliases must contain identical bytes. The manifest is a consistency check and cannot authenticate the original source.

A profile pins each manifest. A capture recipe includes `capture_id` covering the manifests, any historical files and saved selection, plus the profile contents when used. Changes to the selected slot, mapping, protections or any pinned capture invalidate the old review. Even reformatting the JSON profile changes its fingerprint. Preserve the originals, review the new files, create a new profile and draft again. Never copy a new fingerprint into an old recipe to bypass a mismatch.
