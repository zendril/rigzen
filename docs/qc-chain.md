# Edit a QC signal chain

Use `tone chain` to change one block in a catalog draft. It returns a proposed YAML definition, leaves the original file alone and never opens a device. The assistant can call `tone_chain` with the same edit object on the accepted catalog tone.

| Player request | Example edit | Connected catalog session |
| --- | --- | --- |
| Add a drive | `{"operation":"insert","at":"R1C5","block":{"id":10}}` | Supported in an empty cell on a supported path |
| Move that drive | `{"operation":"move","at":"R1C5","to":"R1C2"}` | Requires the move trial and a vacant destination |
| Replace a pedal | `{"operation":"replace","at":"R1C3","block":{"id":10}}` | Requires the replace trial and a different supported model |
| Remove a pedal | `{"operation":"remove","at":"R1C3"}` | Requires the remove trial. Keep at least one other block |

## Draft the change

Choose the actual model ID and supported controls with `tone models` or `tone_catalog`. Use the same private catalog, compatible library and trial evidence as the original session. The examples assume a free R1C5 and use model 10 for illustration.

```sh
rigzen tone chain private/tone.yaml --catalog private/catalog.json --evidence private/trials --edit '{"operation":"insert","at":"R1C5","block":{"id":10}}'
```

An insert or replacement accepts a complete `block`, including any controls, bypass or asset names. A move carries the entire block to an empty cell. Replacement requires a different model. Keep at least one block and the same routing. To [add a linked row or a parallel path](qc-routing.md), preview the complete revised definition. Use `tone adjust` for a settings change on an existing model.

Read `structural_changes` and `yaml`. Pass `--yaml` to print only the requested definition. To edit several cells together, provide a complete revised definition to `tone preview` or `tone_preview`. A separate `--simulate` catalog session can accept all four operations. With multiple indistinguishable copies, the preview lists cell changes where it cannot identify a unique move.

### Audition an alternative

For a supported shared bypass, `alternative.yaml` may offer to bypass an unwanted pedal. For a replacement, it keeps that pedal bypassed and puts the new block immediately after it, or immediately before it when only that cell is free. Other active blocks stay in order. The original still occupies a cell and may consume DSP. The two sounds may differ.

Rigzen checks the alternative on a synthetic row. It omits the proposal if the bypass or encoder is unsupported, or both adjacent cells are occupied. The proposed alternative is never substituted automatically. To try it, send that specific YAML through the usual preview and approval steps.

If someone occupies the proposed cell before a connected preview or before the first write, Rigzen stops the entire operation, including the bypass. A scene-assigned bypass also rules out a shared bypass proposal.

## Move, remove or replace a connected block

On a full-size CorOS 4.1.0 QC, CLI and MCP produced the same move preview on a row with three blocks. Moving the drive took one request. Adjusting it at the new address took one more. Replacing it took one block request and one setting, then removing the replacement took one request. The amp, delay and scene settings survived all four revisions without another preset selection.

Each operation requires its own [completed isolated trial](qc-structure.md) for this QC and catalog. Include that directory with another `--evidence` argument on every session call, including offline status and replay. Check `verified_structural_operations` in `tone models`. Without a matching trial, the requested edit stays a draft.

Use the same serial row and the same name. Change one block per revision and keep all other settings unchanged. The affected block must have no expression or scene assignments, file selectors or plugin dependency. A move transfers the settings, insertion defaults and any supported manual changes to an empty cell. A removal or replacement stops if the source has unresolved manual changes. Adopt those changes or resolve them before asking for a new preview.

Read `structural_change` in the connected preview. The first phase sends one structural request with no preset selection. Rigzen checks the changed cells and the rest of the working grid before accepting the result. For a replacement, the settings pass uses the independently checked defaults of the new block. The operator must include `--allow-structure` to grant these edits to MCP. Check both `permits_structure` and the specific operation in `verified_structural_operations` in `tone_status`.

## Preview and apply a connected revision

Start with a [verified connected catalog tone](qc-catalog.md#edit-a-connected-catalog-tone). Keep monitoring isolated and use the original equipment declarations and evidence on every call. Update the working definition with the proposed YAML. Omit `--position` during revisions.

```sh
rigzen tone preview private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device
rigzen tone apply private/tone.yaml --catalog private/catalog.json --evidence private/trials --session private/session --device --muted --approve PREVIEW_ID
```

Use the exact `preview_id` for the revised definition. An insertion preview lists the new cells under `placement`, edits to existing controls under `changes` and the complete requested tone under `requested`. Its `request_count` covers insertions only. Review `min_request_count` and `max_request_count` for the combined operation.

The connected editor checks current settings and conflicts before placing anything. It reads back each new cell, checks its neighbors and independently reads the fresh insertion defaults before computing the settings pass. Existing cells keep their original defaults. Unrelated supported manual changes remain pending until reconciled. Identical revisions send zero writes.

For MCP insertions, the operator must include `--allow-inserts` when attaching to the verified session. Check `permits_insertions` in `tone_status`. Use a complete `tone_preview` and a separately authorized `tone_apply`. A chain proposal carries no approval.

If a phase stops, preserve the working grid and private session. Inspect `tone status` offline before doing anything else. Never repeat an uncertain write. `tone confirm` can complete a missing final independent read only after the required receipts and per-write readbacks are present. Saving remains a separate operation.

## Compare archived observations

To inspect one structural edit offline, add `--before` and `--after` with two existing private vacant working-grid observation directories. Supply the definition from before the edit.

```sh
rigzen tone chain private/before.yaml --catalog private/catalog.json --edit '{"operation":"move","at":"R1C5","to":"R1C2"}' --before private/read1 --after private/read2
```

This check requires successive observations on the same device and vacant position, an unchanged directory and compatible catalog, an untitled dirty serial row on scene A, and no MIDI records or footswitch mappings. Affected cells must be free of assignments and sidechains. A move must exchange the original model and bypass bytes with the empty cell. An insertion or replacement checks the incoming model layout and supported insertion defaults. Unrelated fields must stay unchanged except for device-controlled DSP layout codes.

The comparison checks working-grid structure only. It cannot identify a native command, verify requested settings or saved state, authorize a write, or replace a session journal. Synthetic testing cannot establish the sound, hardware response or available DSP capacity.
