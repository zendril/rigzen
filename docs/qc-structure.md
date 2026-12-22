# Verify a QC structural edit

Each trial exercises one operation on the disconnected third row or on both branches of a disconnected split across rows 3 and 4. Use a private backup of a **clean, selected vacant position** and a different vacant position in the same local setlist. The trial starts and finishes on scene A at the original blank. A completed journal applies only to the same unit, firmware, model declarations, route scope and operation.

## Verify a serial row

| Trial | Fixed test | Expected return |
| --- | --- | --- |
| `remove` | Delete Chief DS1 (10) at R3C3 | The cell must exactly match its empty state. A fresh insertion must restore its original model and bypass bytes. |
| `replace` | Replace Chief DS1 at R3C3 with Low-High Cut (4003) | First measure Low-High Cut at R3C3 on the starting blank. Use the spare to compare replacement against that independent insertion, then restore Chief DS1 exactly. |
| `move` | Move Chief DS1 from R3C3 to vacant R3C5 | The model and bypass bytes must exchange with the vacant cell in both directions. |

Gain (16005) at R3C1 must stay unchanged throughout each edit and reversal. A removal also requires the same empty model and bypass bytes as the untouched cell in the corresponding column on the other primary row. The trial checks all other cells, routing and metadata, allowing only device-managed DSP layout codes to change outside the touched cells. It sends no parameter, asset, routing or save requests. It makes two blank selections and checks the original clean grid byte for byte at the end.

## Verify both branches

Use `--parallel` with `--structure` to test the same operation separately on rows 3 and 4. Rigzen sets a temporary split from column 2 through column 5 on the disconnected pair. Each branch has a Gain at column 2 that must stay active and unchanged. Each test block starts in column 3. Movement uses column 5 on the same row. For replacement, the trial first measures Low-High Cut in both positions on a separate clean grid with the same split and Gain blocks.

The parallel plan includes nine working requests for movement or removal and fourteen for replacement. Each plan includes two additional blank selections. Both edit reversals must preserve the opposite branch, the split, all lane settings and all unrelated cells. The final selection must restore the exact original clean grid. The trial never connects a port or saves a preset.

Keep the parallel journal separate from the serial journal. Supply both directories as repeated `--evidence` arguments for the corresponding edit on a split grid. Each operation requires its own pair of proofs. Existing serial journals remain valid for a single row and linked serial rows.

## Verify a path change

Each of these operations has a separate preview, approval and journal. Use the same isolation and vacant-slot requirements as for other structural tests.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --parallel --structure transfer
rigzen qc-catalog verify --capture private/blank --spare 8 --parallel --structure collapse
rigzen qc-catalog verify --capture private/blank --spare 8 --parallel --structure stereo
```

The transfer trial moves a block to the opposite branch and back in each direction, preserving active neighbors. Collapse removes the final lower block and resets the split points. For a [connected change](qc-chain.md#move-between-branches-or-remove-a-route), include the matching structural evidence in the catalog session. Unlinking a serial row uses the serial removal proof and independent checks of both port changes.

The stereo trial switches Normal to Split and back with active test blocks at R3C3 and R4C3. Each direction sends a single request to the row 3 combined splitter (10004). The readback must show the same change at parameter index 1 on that splitter and on the simple splitter (10002), across all eight scenes on both. Both selectors must start in Normal, shared and unassigned. Any disagreement, partial change or change to any other byte stops the trial before another request.

Review the required mirror in the new preview and use its fresh plan ID. Earlier approvals and journals covering only the combined splitter cannot authorize or verify this trial. A complete matching reversal is one prerequisite for a [separately authorized working session](qc-routing.md#switch-the-row-3-stereo-selector). It grants no device access and makes no claim about the sound.

## Review and run

Use the [QC model trial setup](qc-catalog.md) for the private capture and monitoring checks. Keep vendor editors closed, monitoring isolated, and the device untouched throughout. In this example the selected position is distinct from vacant slot 8. Substitute the actual alternate position and operation. Include the same isolation declarations on both calls.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --structure remove
rigzen qc-catalog verify --capture private/blank --spare 8 --structure remove --execute --muted --approve PLAN_ID --out private/remove-trial
```

The first call is offline. Review the positions, model IDs, human-readable addresses, zero-based step list and request counts. The second call requires the exact approved plan and an unused output directory. The QC must still match the original backup and live output checks. A nonempty or dirty starting grid is refused. For a parallel trial, add `--parallel` to both commands, use the new plan ID and choose a separate output directory. Caller-defined blocks, positions within the row and arbitrary commands are unavailable.

Keep the journal, plan, backup and readbacks private. Supply the completed folder using `--evidence` along with any required model trials. Rigzen recreates the approved plan, checks the output guard, reconstructs the packets and validates every recorded transition through the final clean-blank receipt. A partial run grants no structural permission. Model defaults, parameter permissions, asset support, audio and saved-preset recall require separate checks.

**On failure, stop.** The QC may still contain temporary test blocks. A failed comparison or uncertain delivery never triggers a retry, inverse command or automatic selection. Inspect the private journal and fresh state before any new operation.

## Results on CorOS 4.1.0

On a full-size QC, removal, replacement and movement each passed a separate trial. Each trial restored the affected cells, preserved the neighboring Gain block and returned to the original clean blank with the directory unchanged. Separate parallel trials on the same firmware verified all three operations in both branches, including replacement against independent insertions. Both Gain blocks, the split and the opposite branch were preserved through each edit. All three trials returned to the original blank. None saved a preset. To use the results on an existing tone, follow the [connected chain workflow](qc-chain.md).

## Protocol basis

The [Neural DSP manual](https://neuraldsp.com/manual/quad-cortex) describes grid editing and MIDI controls. Our wire reference is the independent [QC protocol description, grid section](https://github.com/lexasoft123/qc-mcp/blob/00132d284c34e5ef472a2559d7c14201005e9982/PROTOCOL.md#L144-L155) and [message field definitions](https://github.com/lexasoft123/qc-mcp/blob/00132d284c34e5ef472a2559d7c14201005e9982/proto/ProductionAutomation.proto#L214-L231). Rigzen sends a single addressed Grid deletion or replacement. GridMove carries a single drop and the complete pre-move layout of model IDs. Every operation requires separate correlated reads of the working grid.

The independent move report names CorOS 4.1.1. Rigzen targets full-size QC firmware 4.1.0. Neither desktop UI behavior, the third-party report nor a synthetic test establishes support on a particular unit. The isolated test excludes cross-row moves, swaps, scene or expression assignments on the affected model, footswitch mappings, sidechains, live audio and saved content.
