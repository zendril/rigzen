# Verify a QC structural edit

Each trial exercises one operation on disconnected row 3 of an otherwise empty, unsaved Quad Cortex grid. Use a private backup of a **clean, selected vacant position** and a different vacant position in the same local setlist. The trial starts and finishes on scene A at the original blank. A completed journal applies only to the same unit, firmware, model declarations and operation.

| Trial | Fixed test | Expected return |
| --- | --- | --- |
| `remove` | Delete Chief DS1 (10) at R3C3 | The cell must exactly match its empty state. A fresh insertion must restore its original model and bypass bytes. |
| `replace` | Replace Chief DS1 at R3C3 with Low-High Cut (4003) | First measure Low-High Cut at R3C3 on the starting blank. Use the spare to compare replacement against that independent insertion, then restore Chief DS1 exactly. |
| `move` | Move Chief DS1 from R3C3 to vacant R3C5 | The model and bypass bytes must exchange with the vacant cell in both directions. |

Gain (16005) at R3C1 must stay unchanged throughout each edit and reversal. A removal also requires the same empty model and bypass bytes as the untouched cell in the corresponding column on the other primary row. The trial checks all other cells, routing and metadata, allowing only device-managed DSP layout codes to change outside the touched cells. It sends no parameter, asset, routing or save requests. It makes two blank selections and checks the original clean grid byte for byte at the end.

## Review and run

Use the [QC model trial setup](qc-catalog.md) for the private capture and monitoring checks. Keep vendor editors closed, monitoring isolated, and the device untouched throughout. In this example the selected position is distinct from vacant slot 8. Substitute the actual alternate position and operation. Include the same isolation declarations on both calls.

```sh
rigzen qc-catalog verify --capture private/blank --spare 8 --structure remove
rigzen qc-catalog verify --capture private/blank --spare 8 --structure remove --execute --muted --approve PLAN_ID --out private/remove-trial
```

The first call is offline. Review the positions, model IDs, human-readable addresses, zero-based step list and request counts. The second call requires the exact approved plan and an unused output directory. The QC must still match the original backup and live output checks. A nonempty or dirty starting grid is refused. The operation name is the only test selection. Caller-defined blocks, positions within the row and arbitrary commands are unavailable.

Keep the journal, plan, backup and readbacks private. Supply the completed folder using `--evidence` along with any required model trials. Rigzen recreates the approved plan, checks the output guard, reconstructs the packets and validates every recorded transition through the final clean-blank receipt. A partial run grants no structural permission. Model defaults, parameter permissions, asset support, audio and saved-preset recall require separate checks.

**On failure, stop.** The QC may still contain temporary test blocks. A failed comparison or uncertain delivery never triggers a retry, inverse command or automatic selection. Inspect the private journal and fresh state before any new operation.

## Results on CorOS 4.1.0

On a full-size QC, removal, replacement and movement each passed a separate trial. Each trial restored the affected cells, preserved the neighboring Gain block and returned to the original clean blank with the directory unchanged. None saved a preset. To use the results on an existing tone, follow the [connected chain workflow](qc-chain.md).

## Protocol basis

The [Neural DSP manual](https://neuraldsp.com/manual/quad-cortex) describes grid editing and MIDI controls. Our wire reference is the independent [QC protocol description, grid section](https://github.com/lexasoft123/qc-mcp/blob/00132d284c34e5ef472a2559d7c14201005e9982/PROTOCOL.md#L144-L155) and [message field definitions](https://github.com/lexasoft123/qc-mcp/blob/00132d284c34e5ef472a2559d7c14201005e9982/proto/ProductionAutomation.proto#L214-L231). Rigzen sends a single addressed Grid deletion or replacement. GridMove carries a single drop and the complete pre-move layout of model IDs. Every operation requires separate correlated reads of the working grid.

The independent move report names CorOS 4.1.1. Rigzen targets full-size QC firmware 4.1.0. Neither desktop UI behavior, the third-party report nor a synthetic test establishes support on a particular unit. The isolated test excludes cross-row moves, swaps, scene or expression assignments on the affected model, footswitch mappings, sidechains, live audio and saved content.
