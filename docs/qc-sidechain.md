# Select an upstream sidechain on a verified grid

Start with exactly two blocks on row 1. Put a supported source earlier than model 5018. Check `source_models` and `source_cells` in the catalog session scope, then verify that the live selector actually offers this block. The examples below use model 10 at R1C1 and model 5018 at R1C3. Start a [catalog session](qc-catalog.md) without any sidechain declaration and verify the placement. Keep the original catalog session and trial evidence throughout.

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

The catalog describes all possible grid addresses. The checked menu on this layout contains fourteen fixed choices followed by one available block. Its display name and dynamic address must agree with the occupied upstream cell. Rigzen checks all eight stored selector values, the source and sink flags, other input and cell flags, the original routing and the rest of the working grid. Repeating the selected source needs zero writes. Other edits must wait until the link is Off. Physical input choices, Follow Input, multiple sources and assigning a sidechain during placement remain outside this connected scope.

A sidechain is a working-only edit in this layout. To save a regular tone or change its layout, apply `sidechain: "Off"` first. Then remove the sidechain field and apply that separate zero-write revision. Reopened named presets cannot change sidechains. A new or unexplained manual connection stops the revision without modifying the working grid. Inspect the physical selector and flags before continuing.

## Connected result

On a full-size QC with CorOS 4.1.0, a Windows trial selected R1C1 in one request. The working grid changed exactly the R1C1 source flag, the R1C3 sink flag and all eight shared selector values. Repeating the selection needed zero writes. A separate Off revision restored the original working bytes exactly. Its repeat also needed zero writes. Audio and recall of an active sidechain remain unverified.

A second working session selected R1C2 for a sink at R1C4 after removing a split and unlinking the lower rows. Rigzen verified the source selection and Off on the same grid. Both repeated previews requested zero changes. The test ended with a verified discard and no save.
