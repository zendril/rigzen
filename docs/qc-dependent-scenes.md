# QC scene settings with a fixed parent or measured default

Ask for “Keep the delay synced and give scene B a dotted eighth.” The shared Sync switch determines whether the delay uses a note or milliseconds. A scene table can change the note only when that choice is active on insertion and verified on this QC.

Run `rigzen tone models MODEL --catalog private/catalog.json --evidence private/shared --evidence private/dependent` and check `catalog_session.scene_dependent_keys`. Keep the same evidence order for [catalog drafts and connected sessions](qc-catalog.md) and for the attached MCP server. The catalog explains each setting's required parent value. Use exact labels for choices and display units for numbers.

For a model listing `SYNC NOTE` as a scene dependent with `SYNC` on, a block's controls can look like this.

```yaml
controls:
  SYNC: true
  SYNC NOTE: {A: "1/4", B: "1/8D"}
```

Keep the parent shared and unchanged. The editor rejects a different parent value or assignment scope, even when the requested revision would undo a manual change. Scenes omitted from a table inherit the insertion value. A repeated matching revision requests zero writes. Use the [ordinary scene workflow](qc-scenes.md) to make changes, inspect the preview and separately approve any edits. Saving remains a separate operation.

## Verify dependent settings on one model

Use an isolated QC, a current capture of a clean vacant position and a different verified free position. Confirm that monitoring is isolated before using any output flags. First complete the [extended shared-control trial](qc-catalog.md) with version 6 evidence for this model. Preview the dependent trial offline.

```sh
rigzen qc-catalog verify --capture private/blank --spare 14 --id 6001 --scene-batch dependent --evidence private/shared
```

Review the listed controls, shared trial ID, required parent, insertion values, proposed steps and blank selections. To run the exact trial, repeat its arguments with `--execute --muted --approve PLAN_ID --out private/dependent` after confirming the physical test setup. Keep both trial directories private. Use the shared run first when replaying the dependent trial.

The trial uses one isolated insertion per model at R3C1. It checks the parent and each child against the measured starting values before assigning anything. Each child gets an assignment, an A-only edit and a reversal. Every step checks the complete grid including the other seven scenes. The other blank clears the temporary assignments. The trial returns to the clean start without saving a preset.

Only numeric controls and static named choices with a single binary parent qualify. The same shared trial must have verified the parent, the active child and their reversals. Missing or conflicting evidence, parent changes, linked modes, chained dependencies, multiple parents on a model and inactive controls cannot authorize this trial. The `numeric`, `switches` and `all` batches retain their previous scope.

On a full-size QC running CorOS 4.1.0, the isolated trial verified `SYNC NOTE` on model 6001 with `SYNC` on, plus `OD CONTENT` and `OD VOLUME` on model 1176 with `CHANNEL` set to `OD`. All 11 grid requests and both blank selections passed. The second control on 1176 retained the first assignment. The original blank returned byte for byte. Offline replay exposed all three controls and validated a two-block definition with A/B scene overrides. This trial covered grid readback only. Listening and saved recall of this combination remain unverified.

Including that trial, 11 runs verified 66 dependent settings on 60 models. Half were named choices and half were numeric controls. All 258 grid requests and 66 selections passed. The other seven scenes and the shared parent stayed unchanged. Each run returned to the original blank with the directory intact. After replay with the matching shared evidence, the catalog offered all 66 for scene editing.

## Verify numeric controls with measured defaults

Some cabinets load microphone positions and distances that differ from their declared defaults. Use a separate numeric batch after completing shared adjustment and reversal trials for *every* eligible numeric control on that model. Supply every required shared journal, including earlier trials that verified only some of the controls.

```sh
rigzen qc-catalog verify --capture private/blank --spare 14 --id 12001 --scene-batch measured --evidence private/shared --evidence private/remaining
```

This preview pins each insertion value and requires the same musical step as the verified shared adjustment. A missing receipt for any eligible control rejects the preview. A changed start anywhere on the inserted block stops the trial before its first assignment. The trial assigns one field at a time and preserves all previously verified tables until the block is cleared. It never changes microphone selection. Use a separate `switches` trial for eligible independent switches.

Use the same approval process as above. When replaying the scene trial, supply the original shared journals first. A declaration file, insertion measurement or unfinished scene journal alone cannot enable these controls.

On the same QC, model 12001 passed all nine numeric scene trials with 28 grid requests. Both microphone distances and both positions needed measured defaults. A separate seven-request trial verified the two independent polarity switches, `phi [6]` and `phi [14]`. Each run returned to the exact starting blank after two selections. Replaying both runs with the matching shared numeric and switch evidence exposed nine numeric controls and both switches for scene editing. These results verify assignment and scene A readback. They do not establish audio quality or saved recall.
