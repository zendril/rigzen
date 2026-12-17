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

Use a scene with supported controls. Edit only `value` fields in the [recipe](recipes.md) and run `plan` again. For a supported saved H90 effect, choose `--block A` or `--block B` instead of `--scene`. Use [stage and recover](recipes.md#stage-and-recover-local-files) to try reviewed edits on new local copies. The profile stays bound to the original captures. Even when a protected source is used for a local copy, it remains protected. Capture-bound plans cannot use the standalone H90 `render` command or be sent to hardware.

For an AI assistant, generate local settings with `rigzen mcp-config --profile stage.json`. The read-only server loads the profile once at startup. Ask it to inspect the rig, call `inspect_links` with an empty argument object, and review unresolved routes before planning. Restart the server to see a new capture. Preset labels and control data can reach the AI provider.

Use [QC preflight](qc-usb.md#check-a-proposed-copy) to check a separate proposed destination against the profile's protected positions and two QC captures. The original profile and recipe stay pinned to the first capture. Pass the later folder separately with `--check`.

## Check a manual scene change

This procedure compares two pairs of working captures. It works without a profile. Plan for any scene switch to affect the audio and potentially recall another H90 program. Protect unsaved work first. If either device shows pending changes or the selection is uncertain, stop before switching. Close other clients and work in a private directory.

1. With both devices steady, run the two reads below. Keep the same preset, setlist, playlist, devices and connections for the whole check.

```sh
rigzen read qc --out qc-before
rigzen read h90 --out h90-before
rigzen summary --qc qc-before --h90 h90-before
```

2. Check the starting scene, QC dirty flag, H90 position and edit marker. A missing marker cannot establish a clean state. Make **one** manual QC scene change, leaving the H90 alone. If you have an independent input observing the MIDI path, use the optional monitor below **during this step**.

3. Allow the rig to settle. Read each device again into a fresh folder. Run the comparison offline.

```sh
rigzen read qc --out qc-after
rigzen read h90 --out h90-after
rigzen summary --before-qc qc-before --before-h90 h90-before --qc qc-after --h90 h90-after
```

The comparison requires different active scenes, the same QC position, matching directory summaries, identical working grid bytes and a matching H90 playlist including program IDs. A failed check leaves the captures available for separate inspection. Read `captures.scene_check` for both scenes, dirty flags, edit markers and working slots. A slot change can select an alias of the same program. A byte difference in the H90 snapshot may reflect controls or other state. Identical replies cannot exclude a recall of the same program.

The second pair supplies the ordinary inspection and recipe target. All four manifests and any supplied log are bound to the recipe. Use the same flags with `inspect`, `mcp-config`, `recipe` and `plan`. MCP exposes the evidence through `inspect_rig` and `plan_changes`. It cannot operate the monitor. Profiles, loose exports and slot overrides cannot be mixed with a scene check.

### Check a change of QC preset

Use the four existing capture folders and **explicitly** request the preset comparison. A scene check continues to reject a different QC position. Supply the receiving channel and the raw program number for H90 slot 1. The example assumes a linear mapping.

```sh
rigzen summary --before-qc qc-before --before-h90 h90-before --qc qc-after --h90 h90-after \
  --preset-change --channel 1 --first-pc 0 --midi-log events.json
```

Read `captures.preset_check` and `captures.links` together. The first identifies the QC positions, whether the new default scene was active, the predicted preset-load PC and slot, and the H90 selection actually observed. A matching native program can have a different slot when aliases exist. An ambiguous mapping, extra QC MIDI configuration or unknown bank keeps the prediction unresolved. The comparison checks both directory summaries and both playlist listings. When available at both ends, it also checks QC identity and order and every saved H90 file. Look for `qc_identity_order_checked` and `saved_files_unchanged`. Legacy captures can lack the former. A null count means the files were unavailable for comparison.

Both scene and preset checks retain the ordered log and report `midi_activity` by channel. For preset changes, `midi_comparison` distinguishes a missing log, an empty window, unrelated traffic, bank select, a single expected PC and repeated or mixed values. A repeated value means the same number appeared more than once on that channel. Different presets can send the same PC. A matching final PC alone does not establish a direct switch, delivery or the cause of a recall.

Use the same inputs with `inspect`, `recipe`, `plan` or `mcp-config`. Recipe bindings include the map, both pairs of captures and any log. Changing the mapping or log invalidates the review. All comparisons are offline.

### Optional input-only MIDI monitor

The experimental monitor requires Windows or macOS. First establish that an input actually observes the path you want to test. A USB connection to a pedal alone cannot establish what travels over a separate MIDI cable. List the available input names and substitute an exact, unique name for the example below. Input names can be private.

```sh
rigzen monitor --list
rigzen monitor --input "Example MIDI Tap" --seconds 10 --out events.json
```

Wait for the listening prompt, switch the scene once and let the window finish before the second pair of reads. Supply the log when reviewing the two capture pairs.

```sh
rigzen summary --before-qc qc-before --before-h90 h90-before --qc qc-after --h90 h90-after --midi-log events.json
```

The monitor opens one input and no output. It keeps up to 512 program change and control change messages in a 1–60 second window, default 10 seconds. It discards notes, SysEx and other traffic. An overflow or malformed PC/CC message invalidates the window. The new JSON file contains relative arrival times in milliseconds, channels numbered 1–16 and raw data numbered 0–127. The monitor omits the port name.

A missing log and a log with zero events have different meanings. An empty log could come from the wrong input, dropped events, or a disconnected path. The tool cannot verify the order or timing of user-supplied files, physical device identity, the source of an event, or what caused a recall. Keep the endpoint observations separate from any preset-load prediction.

## When evidence changes

Rigzen verifies file checksums, redecodes the captured bytes and checks the report against them. Full H90 captures require matching native IDs and titles at all 99 positions. Aliases must contain identical bytes. The manifest is a consistency check and cannot authenticate the original source.

A profile pins each manifest. A capture recipe includes `capture_id` covering the manifests, any historical files and saved selection, plus the profile contents when used. Changes to the selected slot, mapping, protections or any pinned capture invalidate the old review. Even reformatting the JSON profile changes its fingerprint. Preserve the originals, review the new files, create a new profile and draft again. Never copy a new fingerprint into an old recipe to bypass a mismatch.
