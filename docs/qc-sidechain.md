# Select an upstream sidechain on a verified grid

Start with exactly two blocks on row 1. Put a supported source before a model with a matching `SOURCE` declaration. Models 5018 through 5021, 16007, 16008, 16013, 24004 and 24007 are candidates on CorOS 4.1.0. Each requires the ordinary model evidence for this unit and a fresh check of its own grid. These nine models passed the connected trial below. Four more require [a separate qualification](#qualify-a-different-selector-on-a-vacant-grid). Check `source_models` and `source_cells` in the catalog session scope, then verify that the live selector actually offers this block. The examples below use model 10 at R1C1 and model 5018 at R1C3. Start a [catalog session](qc-catalog.md) without any sidechain declaration and verify the placement. Keep the original catalog session and trial evidence throughout.

```yaml
format: rigzen.tone
version: 1
name: Keyed
blocks:
  R1C1: {id: 10}
  R1C3: {id: 5018}
```

Inspect the revision before applying it. Add `sidechain: R1C1` to R1C3 outside `controls`. Keep other settings unchanged. Use the controls below with the original `--catalog` and repeated `--evidence` options.

```sh
rigzen tone adjust private/base.yaml --catalog private/catalog.json --at R1C3 --control sidechain --value R1C1 --yaml
rigzen tone preview private/keyed.yaml --session SESSION --catalog private/catalog.json --evidence private/trials
rigzen tone preview private/keyed.yaml --session SESSION --catalog private/catalog.json --evidence private/trials --device
rigzen tone apply private/keyed.yaml --session SESSION --catalog private/catalog.json --evidence private/trials --device --muted --approve PREVIEW_ID
```

For MCP, attach with `--allow-inserts --allow-routing` and request `tone_adjust` with `{"at":"R1C3","control":"sidechain","value":"R1C1"}`. Use `tone_apply` with the returned `preview_id` after reviewing the change. Change the value to `"Off"` in a separate approved revision to release the link.

The catalog describes all possible grid addresses. The checked menu on this layout contains fourteen fixed choices followed by one available block. Its display name and dynamic address must agree with the occupied upstream cell. Rigzen checks all eight stored selector values, the source and sink flags, other input and cell flags, the original routing and the rest of the working grid. Repeating the selected source needs zero writes. While the source stays fixed, you can separately review shared numeric edits to the two blocks. Rigzen checks the original link before projection and requires the exact same menu, flags and selector in the result. Combining a source change with a settings edit is blocked. Physical input choices, Follow Input, multiple sources and assigning a sidechain during placement remain outside this connected scope.

To keep the current link, leave the explicit sidechain in the accepted definition. Use the [separate save review](qc-catalog.md#save-and-verify-a-recall) and inspect `checked_route` for the source address and model, sink address and model, and shared selector. The save must preserve the complete grid during creation and recall. [Reopening](qc-reopen.md) keeps the source fixed, including an explicit Off. To change the layout before saving, apply `sidechain: "Off"` first. Then remove the sidechain field and apply that separate zero-write revision. A new or unexplained manual connection stops the revision without modifying the working grid. Inspect the physical selector and flags before continuing.

## Qualify a different selector on a vacant grid

Four CorOS 4.1.0 models have a separate qualification path. `tone models ID --catalog CATALOG --evidence MODEL_TRIAL` lists a `sidechain.qualification` entry only after checking the declaration and the model trial for this QC. Check the exact selector before starting.

| Model | Selector | Native index | Additional requirement |
| --- | --- | --- | --- |
| 16011, 16012 | TRIGGER | 4 | INPUT remains Mono in all eight scenes |
| 18012 | SOURCE | 51 | Exact Multivoicer layout |
| 30001 | S/C SOURCE | 37 | Exact synth layout |

Start a new [catalog session](qc-catalog.md) from a clean vacant position on scene A. Use a different vacant destination. Place only model 10 at R1C1 and the selected model at R1C3, with no settings or sidechain. Apply this plain placement and repeat its preview. Confirm zero requests. Use the same private catalog and model trial directories for each step. Include monitoring declarations that match the physical setup.

```sh
rigzen tone qualify-sidechain --session SESSION --catalog CATALOG --evidence MODEL_TRIAL
rigzen tone qualify-sidechain --session SESSION --catalog CATALOG --evidence MODEL_TRIAL --device
rigzen tone qualify-sidechain --session SESSION --catalog CATALOG --evidence MODEL_TRIAL --device --muted --approve BUILD_ID
rigzen tone status --session SESSION --catalog CATALOG --evidence MODEL_TRIAL
```

The first preview checks the last verified readback offline. The second verifies the current placement without changing the grid. Both must show the same `build_id`, the expected model, the one source at R1C1, and the two changes R1C1 and Off. An unsupported menu or companion control stops qualification. If no trial was started, review and discard the ordinary placement.

The explicit approval covers one selection and its reversal. Each request requires a complete matching readback before continuing. Rigzen checks that repeating each selection would require zero requests, then independently verifies every restored byte. A completed trial allows only a separately reviewed [discard](qc-catalog.md). Inspect `tone status` if anything interrupted the trial. Never retry an uncertain operation.

After a verified return to the original clean blank, include the **whole trial session directory** as another `--evidence SESSION` alongside the original model trials. The inventory accepts the same directory in `qc.evidence`. Replay checks the original model evidence, placement, both selector requests and readbacks, independent final read, discard approval and return. A profile or status report alone grants no permission.

The resulting `connected_scope` allows a separate working revision in a new vacant session with the identical two-block grid and defaults. Choose R1C1 or Off on R1C3. Other positions, settings edits while this selector is present, saving, reopening and variation are outside this trial. Editing the sidechain never proves audio performance.

### Confirm a restored trial before discard

Use this check only after a complete qualification has confirmed both requests, the exact restored working grid and an unchanged directory. The pedal must still be on that same unsaved grid. If the offline discard review cannot reconcile the session catalogs, check the original journal. A missing readback, a changed grid or an attempted discard cannot be repaired by this procedure.

For a completed trial without a discard attempt, take two new, consecutive, read-only observations. Replace POSITION with the current vacant working position. Keep both original observation folders and the trial receipt intact.

```sh
rigzen read qc --target --vacant-position POSITION --out SESSION/sidechain-trial/discard-check
rigzen read qc --target --vacant-position POSITION --out SESSION/sidechain-trial/discard-repeat
```

Both reads must match the verified return, each other and the original session’s device, catalog definitions and directory. They must be later than the trial and in order. Each must reproduce the complete restored working bytes. Preview the discard again. Inspect `discard_observations_sha256` and the destination. The new approval binds all three observations. Changing or removing a read invalidates it. This grants no edit or save permission.

## Connected result

On a full-size QC with CorOS 4.1.0, Windows trials selected R1C1 in one request for each of the nine SOURCE models listed above. The working grid changed exactly the R1C1 source flag, the R1C3 sink flag and all eight shared selector values. Repeating the selection needed zero writes. A separate Off revision restored the original working bytes exactly on every model. Its repeat also needed zero writes. Discard returned to the clean blank and preserved all 256 directory entries in each trial.

The four models with separate qualification also passed both requests and exact restoration. For Multivoicer, two independent observations confirmed the restored state before discard. A new session for each of the four then selected R1C1, repeated with zero writes, selected Off and repeated with zero writes. Each session restored the original working bytes and returned to the clean blank with all 256 records unchanged.

Together these tests cover all 13 declared models on the tested two-block layout. The four additional models remain restricted to their qualified defaults. Audio and recall of an active sidechain remain unverified.

A second working session selected R1C2 for a sink at R1C4 after removing a split and unlinking the lower rows. Rigzen verified the source selection and Off on the same grid. Both repeated previews requested zero changes. The test ended with a verified discard and no save.
