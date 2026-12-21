# QC scenes in a catalog tone

Keep a single `rigzen.tone` definition for the song. Scene letters run from A through H. Each scene can have a name, control values and block bypass settings. The connected catalog editor starts on A and returns to A after each verified update.

## Find the supported controls

Use your [private QC catalog](qc-catalog.md#create-a-catalog-draft). Ask the assistant to run `tone_models` with the model ID, or run this offline command.

```sh
rigzen tone models 10 --catalog private/catalog.json
```

Look under `catalog_session` in the model details. Include the same model evidence and private library that the connected editor uses when checking eligibility. For a generated block, [verify a control](qc-catalog.md#verify-a-numeric-setting-by-scene) or [a batch of scene settings](qc-catalog.md#verify-several-scene-controls-together) and supply both its shared and scene evidence.

| Field | Meaning |
| --- | --- |
| `scene_numeric_keys` | Exact numeric control names that support scene assignments on this model. Use the displayed units and range. |
| `scene_switch_keys` | Switches with verified scene support and a matching shared switch trial on the target QC. Use `true` and `false`. |
| `scene_dependent_keys` | [Verified dependent controls](qc-dependent-scenes.md) for which the shared parent must stay at its insertion value. |
| `scene_bypass` | Whether this model supports a separate bypass value in each scene. |
| `eligible` | Whether the catalog and supplied evidence meet the model requirements for a connected session. The actual insertion still needs a fresh readback. |

Use `catalog_session.scene_bypass` for the specific QC and catalog. A generated block needs both an exact shared reversal and an independent [scene assignment trial](qc-catalog.md#verify-bypass-by-scene). Keep other switches, choices and file selections shared unless their own keys support scenes. Scene names belong to the preset and can be edited independently of model support.

On a parallel path, keep an active block in each branch in every scene. The editor checks intermediate bypass states as well as the final state. If a change would disable the last active block first, the preview shows `branch_bypass_order` with the needed enable first. Check that order when approving the revision.

With the tested CorOS 4.1.0 catalog and all matching evidence, CLI and MCP discovery agreed on 4,680 scene controls across 578 of the 599 grid models. This includes the [4,512 controls checked in the connected batches](qc-catalog.md#connected-scene-coverage-on-coros-410). Use the keys returned for your own catalog and evidence when drafting a tone.

For example, model 1028 can use `FAT: {A: false, B: true}` and model 1183 can use `BRIGHT: {A: true, H: false}` under `controls`. Check `scene_switch_keys` with the matching [extended trial evidence](qc-catalog.md#test-switches-and-dependent-controls) before using either setting in a connected session. The similarly named `BRIGHT` on 1181 has assignment evidence only and stays shared. The editor checks all eight switch values, including inherited scenes, and stops if a position falls between off and on.

## Write the first two scenes

This example bypasses the drive in A and enables it in B. A true bypass value means the effect is off. `TONE` stays at the same setting in every scene.

```yaml
format: rigzen.tone
version: 1
name: Stage
scenes: {A: Clean, B: Lead}
blocks:
  R1C1:
    id: 10
    controls:
      DISTORTION: {A: 3, B: 6}
      TONE: 5
    bypass: {A: true, B: false}
```

Unspecified slots in an assigned control or bypass table inherit the value measured when Rigzen inserted the block. For example, scenes C through H above keep the original drive and bypass values. An omitted name inherits the original label. An explicit empty string requests a blank label. Names can use up to 32 UTF-8 bytes without control characters.

Check the definition offline and keep the normalized YAML, including its catalog fingerprint, in the private library.

```sh
rigzen tone check private/stage.yaml --catalog private/catalog.json --yaml
```

## Copy and refine a scene

Ask for “Copy the lead to H, name it Outro and turn the distortion down to 4.” With a catalog tone already accepted, the assistant can pass this object to `tone_adjust`.

```json
{
  "changes": [
    {"at": "scenes", "control": "copy", "scene": "H", "value": "B"},
    {"at": "scenes", "control": "label", "scene": "H", "value": "Outro"},
    {"at": "R1C1", "control": "DISTORTION", "scene": "H", "value": 4}
  ]
}
```

The `scene` field is the destination. One copy per revision runs before the individual edits, even when they appear first in the list. A copy transfers the source scene's assigned settings, including inheritance, from the accepted definition. It leaves the destination name, shared settings and routing alone. Review or adopt any manual changes to the source first if you want them included.

To make the same proposal offline with the CLI, use the same list with `--changes`. The command prints YAML and leaves the input file untouched.

```sh
rigzen tone adjust private/stage.yaml --catalog private/catalog.json --changes '[{"at":"scenes","control":"copy","scene":"H","value":"B"},{"at":"scenes","control":"label","scene":"H","value":"Outro"},{"at":"R1C1","control":"DISTORTION","scene":"H","value":4}]' --yaml
```

Changing one scene of a shared override carries its previous value into the other seven slots. Once assigned, keep the table in the definition. Use `--inherit` or the MCP value `{"inherit":true}` to restore an explicit override, including a label.

```sh
rigzen tone adjust private/stage.yaml --catalog private/catalog.json --at R1C1 --control DISTORTION --scene H --inherit --yaml
```

After removing the last override, `DISTORTION: {}` or `bypass: {}` retains the scene assignment with all eight slots inherited. This form is specific to catalog drafts. Removing the assignment from a connected block is unsupported.

## Review the connected change

Follow the [connected catalog workflow](qc-catalog.md#edit-a-connected-catalog-tone) for authorization, isolated monitoring and the initial vacant position. Keep using that session. Review `scene_assignments`, `changes`, `scene_selections` and `request_count` before approving a revision. The planner groups edits for each affected scene, checks the active scene and the working bytes after each request, and verifies the final grid independently. Renaming a scene needs no scene switch. Matching revisions issue zero writes.

A manual change to B can survive an edit to H. Conflicting changes to the same control in B stop the revision. Resolve pending manual changes before the separate save review. If a write has uncertain delivery, preserve the grid and private session records. Avoid repeating the write. See [completing a missing final read](qc-catalog.md#complete-a-missing-final-read).

On a full-size QC running CorOS 4.1.0, a connected session set eight names and eight gain values on an amp. Changing only its FAT switch on H took three requests to select H, set the switch and return to A. A separate test copied B to H and checked the final settings after a save and recall. See [QC catalog coverage](qc-catalog.md#connected-coverage-on-coros-410).

Another [connected trial](qc-chain.md#connected-linked-and-parallel-results) assigned bypass on two generated blocks in an upper parallel branch. The QC assigned both controls, visited B, bypassed the second block and returned to A. The next revision selected B, enabled the second block, bypassed the first and returned to A. All four requests passed readback. The editor then changed the lower branch without disturbing those masks. The temporary tone was discarded without saving.

Synthetic tests also cover manual changes, conflicts and rejection of a lost label after simulated save and recall. Listening remains open.
