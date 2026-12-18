# Run a guarded level sweep

Compare two to eight QC sounds with one [dry guitar recording](audio.md#choose-a-di). The Windows CLI recalls each selected preset and scene, checks the signal path, temporarily sends the last lane to stereo USB 7/8 and then selects mono USB 5 at the input. It closes the audio stream before restoring the endpoints in reverse order. It checks the original working grid, starting selection, physical output status and observed setlists at the end.

**Keep speakers off or disconnected and listening paths isolated throughout.** Leave linked monitor outputs 3/4 muted. Mute the XLR pair or physically disconnect both XLRs. Leave headphones disconnected or powered off and unable to play passively. Close Cortex Control, H90 Control, DAWs and any software that can forward USB audio to a speaker. Do not touch the rig during a run. Software can check reported port states but cannot tell whether speakers are off or verify the wiring.

## Inspect and preview

Use a full-size QC running CorOS 4.1.0. Resolve all unsaved edits yourself first. The CLI refuses a dirty start. A QC may send its own preset-load MIDI during recall, including when returning to the starting preset. Review the chosen presets' MIDI assignments and isolate any other downstream gear. A directory entry does not reveal all of a preset's MIDI assignments before recall.

From PowerShell in a private directory, run the following with your own names. The first command performs a read-only hardware inspection. The other two commands work offline.

```powershell
rigzen audio inspect --out inventory
(Get-Content inventory/inventory.json -Raw | ConvertFrom-Json).setlists | Select-Object name,factory
rigzen audio recall-plan --setlist 0 --bank 17 --slot A --scene C
```

The inspection writes `working.pb` and `inventory.json`. The private inventory contains linkable device and setlist digests, slot names, active scene, dirty flag and output status. Keep the folder and all run files out of source control. A working grid is an observation. It cannot establish what was saved.

The separate `recall-plan` command and read-only MCP tool `plan_qc_recall` preview the [documented QC MIDI mapping](https://neuraldsp.com/manual/quad-cortex). CC 0 selects the half of the bank, CC 32 the setlist, PC the zero-based position in that half and optional CC 43 the scene. MIDI channel defaults to 1. This preview cannot establish the configured port, duplicate PC filtering or success of a recall. The live sweep uses the QC's native USB connection and observed folder keys. It never transmits these MIDI bytes.

## Rehearse without playback

Use exact setlist names from the inspection, a bank from 1 to 32, a slot from A to H and a scene from A to H. Each `--pass` below denotes one sound. The order determines the reference for the comparison. Supply a mono 48 kHz DI, 3 to 60 seconds long. Every run folder must be new.

```powershell
$selection = @('audio', 'sweep', 'dry.wav', '--inventory', 'inventory',
    '--pass', 'Studio:1B:A', '--pass', 'Factory Library:1C:D')
rigzen @selection --rehearse
```

Only add these arguments when they describe the actual setup.

| Option | Meaning |
| --- | --- |
| `--xlr-disconnected` | Both XLR cables are physically disconnected. Required when that pair is unmuted. |
| `--headphones-off` | No headphone path can produce sound. Required when the QC reports a plug or the state is unknown. |
| `--h90-slot 2` | Verify that the same H90 program in displayed slot 2 stays selected. Required for the supported stereo FX Loop. |
| `--attenuation-db 15` | Apply the same fixed playback reduction to all passes. Default is 12 dB. |

For example, add `$selection += @('--h90-slot', '2')` **before** previewing if the test includes that loop. An identified H90 must have no pending edits. The optional H90 check reads the playlist and working program. It cannot restore a program changed independently or undo third-party MIDI side effects. The QC loop stays as recalled. Use [manual passes](audio.md) to compare loop bypass and engaged states on the same scene.

### Check unfamiliar presets first

For a group of unfamiliar sounds, preview `rigzen @selection --check-routes` with the same isolation options. To run this optional check, review its own plan ID and use `rigzen @selection --check-routes --execute --confirm 'ROUTE_CHECK_PLAN_ID' --out routes`. Confirm isolation at the terminal. This recalls each preset, which may send preset-load MIDI. Rigzen evaluates the requested scene from the readback and records the actual scene separately as `observed_scene`. It leaves lane endpoints alone, opens no audio driver and verifies the return to the starting preset and scene.

Read `route_checks` in `routes/control.json`. Each pass has an `eligible` route or an `unsupported` reason. Only a rejection by the offline signal path analysis allows the check to continue to the next preset. Errors in device state, MIDI, H90, file writes and output checks still stop the run. The check records the original grids only. It cannot establish a successful route change or stand in for a rehearsal. Choose eligible passes, preview the revised selection with `--rehearse` and review the new ID.

### Rehearse the selected paths

Review the output, including `return_to`, the ordered passes, isolation declarations and send peak. Substitute the full displayed `plan_id` below. The CLI also requires a confirmation at the terminal. Rehearsal never opens the audio driver. It changes the working selection and endpoints temporarily.

```powershell
rigzen @selection --rehearse --execute --confirm 'REHEARSAL_PLAN_ID' --out rehearsal
Get-Content rehearsal/control.json
```

## Measure and check the result

After a successful rehearsal, preview the measurement separately and review its different ID. The driver must be a unique eligible Windows Quad Cortex ASIO driver. There is no system audio fallback. Keep the same isolation in place.

```powershell
rigzen @selection
rigzen @selection --execute --confirm 'MEASUREMENT_PLAN_ID' --out comparison
rigzen audio verify-sweep comparison
rigzen audio compare comparison
```

Open `comparison/rigzen-sweep.html` for both routing evidence and measurements. Use the LU difference to compare loudness and the dBTP column to check headroom. The reading covers the digital path through the preset. Physical speaker level, the volume knob, output-stage settings and subjective loudness still require independent checks. Suggested trims are never applied.

`audio verify-sweep` works offline on completed rehearsals and measurements. For a measurement, add `--html new-report.html` to export a fresh report. `audio compare`, `summary --audio` and the read-only MCP server accept the full measurement folder. They recheck its plan, recorded positions, grid hashes, endpoint changes, DI and WAVs. The nested `audio` directory can be opened separately for an audio-only comparison. The audio files alone cannot verify preset labels. The checks establish consistency between local files and cannot authenticate a device or attest to an on-disk preset.

`control.json` records the observed selection, measured path, input gain, final lane volume, pan, loop state and SHA-256 hashes. Compare the three grid files per pass. The only allowed signal changes are the two endpoints, including on a two-row preset. CorOS can update the modified and minimum-compatible version fields on older grids. The controller accepts only the exact 4.1.0 stamps in those two fields and reports them separately. Every other byte must be preserved. A further recall from a dirty working state requires a verified inverse. The final starting preset must match its original bytes exactly, including metadata, with the dirty indication clear.

## Supported paths and failure handling

- The source must be Input 1 on the top row. It can feed Multi Out directly or continue internally to row 3 with Multi Out there. Other inputs must be disconnected and the other lanes empty. Unsupported routing, splits, additional sends, unknown processing blocks, unverified sidechains, active solo and muted signal lanes stop the pass.
- Rigzen accepts a first-row Adaptive Gate (S/C) only with a static **Follow Input** source, a matching dynamic menu and a single marked source at the top input. The same check permits a scene-controlled Doubler when it is bypassed in the requested scene. An otherwise flagged Doubler can also be bypassed across all scenes. Neither bypass exception allows an expression bypass assignment. Rigzen never edits the gate, source selector or bypass settings.
- The checker accepts a last-slot Looper X only in [Grid mode](https://neuraldsp.com/manual/quad-cortex) with static, inactive action switches, MIDI clock start off and pre-roll off. Leave the looper stopped. The working grid alone cannot establish the contents of its buffer or guarantee its real-time transport state.
- Audio is allowed only after fresh readback of the USB-only path. The control thread polls the selection, working bytes and physical mute and connection state. The ASIO callback sends zeros if cancellation is requested or the QC poll expires. The existing USB 1–4 signal check also applies. Detection has latency. Physical isolation remains essential.
- Ctrl+C requests a stop. The controller joins the capture worker before issuing inverse commands and attempts restoration only from a recognized state. It never resends an uncertain write or discards an unknown edit. A failed command can leave a partial journal, including `stopped.txt` or `unexpected.pb`.
- A disconnect, loss of power, external edit or forcibly terminated process can prevent restoration. Keep the listening paths isolated. Check the active preset, scene and lanes against `plan.json` and the original grid before doing anything else. Preserve any unrelated edits. If only the temporary routes remain, disconnect the USB input first, restore the original final output, then recall the original preset and scene without saving the test routes. Run a fresh `audio inspect` and compare `working.pb` with `before.pb`. Never assume silence proves safe routing.

### Recover a partial route

If a stopped run left a temporary USB endpoint in place, leave the grid untouched. Keep the same selection arguments, original DI, inventory, isolation and `--rehearse` setting. Use the interrupted pass number, counting from one. For an interruption on pass two of the example rehearsal, preview the inverse offline and review its separate plan ID.

```powershell
rigzen @selection --rehearse --recover rehearsal --recover-pass 2
rigzen @selection --rehearse --recover rehearsal --recover-pass 2 --execute --confirm 'RECOVERY_PLAN_ID' --out restore
```

Recovery performs no playback. It requires a matching interrupted run, a fresh read of the same selected dirty grid, and an exact match to the known temporary output or both temporary endpoints. It will not clear an unrelated edit. Normal completion produces `after.pb` and `control.json`. Preserve the journals until you have verified the result.

For an interrupted `--check-routes` run, keep `--check-routes` with the original arguments and supply `--recover` and `--recover-pass` as above. This separate recovery plan only returns from a clean, unchanged selection. It requires the exact `unexpected.pb` bytes, matching position and scene, no active MIDI messages on that grid and unchanged output status. It sends no lane commands. An invalid control still excludes a grid from routing and measurement.

Rigzen implements a small subset of [the independently documented QC protocol](https://github.com/lexasoft123/qc-mcp/blob/main/PROTOCOL.md). Live control uses a single exclusive interface. Setlist and scene selections and one lane endpoint at a time are the only sweep edits. Port settings and directory records are read-only. No user presets, factory files, global mutes or gain values are written.
