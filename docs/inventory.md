# Capability inventory

Start with a player request. To change scene B, find the block and its exact control, then check **Scene**. To toggle the entire block, use the bypass row. A scene name, a shared bypass test and an assigned knob are three different operations.

`rigzen inventory` runs entirely offline. It rebuilds each result using the current program, the selected declarations and verified local journals. A report cannot be supplied as proof to an editor. Keep all inputs and outputs in a private folder. The report contains model and control labels and information about the selected examples. It omits raw programs, preset names, device identifiers, local paths and audio.

## Run it

With no inputs the command prints the scope and ten roadmap areas. Missing populations are unknown. To inspect QC declarations, add a catalog. Use the same library and evidence folders that you use for tone discovery.

```sh
rigzen inventory
rigzen inventory --catalog private/catalog.json
rigzen inventory --catalog private/catalog.json --library private/assets.json --evidence private/trial
rigzen inventory --manifest private/inputs.json --html private/coverage.html --out private/coverage.json
rigzen inventory --manifest private/inputs.json --kind qc_bypass --stage scene --state supported
rigzen inventory --manifest private/inputs.json --kind h90_knob --search Mix
rigzen inventory --manifest private/inputs.json --kind h90_program --stage author --state blocked
rigzen inventory --manifest private/inputs.json --mcp
```

The usual output is a summary with counts by group, operation, status and reason, plus the roadmap, candidate QC trials and H90 evidence gaps. The JSON export includes every row. The HTML export is a searchable standalone file. Each export requires a new file. Both views can contain private information.

Use a local JSON manifest for repeatable runs. Paths are relative to the manifest folder unless absolute. Omit either device, optional QC library, evidence, exercises or saves if unavailable. Only supply files you trust. No discovery of neighboring folders or use of paths embedded in receipts occurs.

```json
{
  "qc": {
    "catalog": "catalog.json",
    "library": "assets.json",
    "evidence": ["shared-trial", "scene-trial"],
    "saves": [
      {"session": "saved-session", "evidence": ["shared-trial"]}
    ]
  },
  "h90": {
    "library": "library",
    "examples": [
      {
        "source": "pair.yaml",
        "selection": "outward",
        "exercises": ["exercise"],
        "additional": [
          {"selection": "another-recall", "exercises": ["probe", "restore"]}
        ]
      }
    ],
    "saves": [
      {
        "source": "accepted.yaml",
        "selection": "save-selection",
        "history": ["audition"],
        "stage": "review",
        "saved": "creation",
        "recalled": "recall"
      }
    ]
  }
}
```

- For the QC, use the original [private catalog and trial directories](qc-catalog.md). A missing folder, a mixed unit or a changed journal fails the run. An older plan format can have different proof requirements. Scene bypass requires its own complete trial and matching shared evidence for generated blocks.
- Under `qc.saves`, supply up to 99 [connected catalog sessions](qc-catalog.md#save-and-verify-a-recall) or saved variations. Each must include its own successful creation, departure and recall. By default it reuses the top-level evidence. If that has expanded since the session started, set the entry’s `evidence` to the trial folders used for that session. The optional per-save `catalog` and `library` paths select the original inputs. The target declarations and the QC must still agree with the primary scope. A different scope can invalidate the original approval. The inventory checks the working settings and all unrelated directory entries. It counts the blocks in the recalled example separately from general model coverage. The independent saved file remains unverified.
- To check a subsequent reopen, add `"reopen": "revisit-0123456789abcdef"` to that save entry using its actual direct child name. The inventory replays the parent and every revision in the visit. Under `reopened`, `verified_setting_requests` excludes scene selection and zero-write confirmations. A zero here verifies only the reopen. `repeat_preview_requests` checks the final definition offline. A missing visit gives no reopen evidence. The QC summary separates all verified visits in `reopened_examples` from those with a verified settings change in `reopened_edited_examples`.
- For a [saved variation](qc-reopen.md#save-a-separate-variation), set `variation: true` on the entry and point `session` at the editing visit. Keep the parent journal intact. For an [adopted preset](qc-adoption.md), use the adoption session. Only the new destination counts. A variation requires replay of the original observations, an actual edit, the creation, a return to the unchanged original and recall of the copy. A visit alone or a pair of observations supplies no save evidence. A paired variation also rechecks the four H90 observations and reports preservation of all 99 positions. It counts only as a QC save. The H90 remaining on the expected slot cannot establish MIDI transmission.
- For the H90, supply one to 99 [library selections](h90-native.md) from a single library. List all exercises and necessary restorations for each selection in chronological order. The session must end restored. Omit exercises to inspect a clean selection without attributing later tests.
- For the same H90 example, `additional` accepts up to 32 other selections with exercise records. Each must match the original starting sound and saved program. Each must finish restored. The inventory can count a verified pair before a stop, or a confirmed adjustment followed by a separate verified restoration. The method is recorded on the knob. A missing reversal stays unverified. Only the primary selection can supply measured positions or enable edits.
- Each `h90_program` row checks whether the complete pair can be kept as [an independent file](h90.md#keep-an-independent-h90-program). The `author` stage requires a verified YAML and native round trip. A blocked pair still needs its library example. The H90 summary counts complete pairs under `independent_programs` and their available file controls under `independent_controls`.
- For each editable knob with a native save probe on a resolved pair, `independent_revision` checks the same value through the file editor and working planner. Success requires a single change at the original side and address. Use `file_control` for the file spelling when the pedal label differs. An absent check means the prerequisites were missing. The total `independent_revisions` counts offline plans. Save restrictions, known recall differences and live approvals still apply.
- The H90 summary counts `standalone_position_trials` separately. Each is a proposal for one measured control at a time. An offered trial provides no edit permission. `unverified_tapers` counts working controls whose saved companion fields still require independent verification.
- Under `h90.saves`, add up to 99 [save and recall trials](h90-live-save.md) independently. Supply the accepted live definition, the original selection, ordered working changes, the review folder with its original parent and attempt records, the successful creation and a separate recall. The inventory replays the original save and selection checks. It can report a verified saved file and a failed full recall together. A stale or missing observation is an error. A valid recall with a reproducible difference remains a visible failure.
- Selection and save examples are numbered in the order supplied. Preserve their order across snapshots. A control on side A of one example can have different assignments, routing or saved encoding on another. The algorithm, library example, working selection and saved example populations are counted separately.

An optional `h90.authoring_library` can point to a newer library for drafting. Use the same device and firmware. Keep `h90.library` bound to the original selections and saves, since a new directory can renumber references. The report marks the separate authoring scope. A newer example cannot supply missing live or recall evidence for an older program.

## Check the sounds in a deployment

Use the [example layout](install.md#try-a-layout-offline) or your private
`rigzen.deployment` file. Use `--deployment` alone or alongside a QC catalog
or inventory manifest. Supply the original layout at startup. Exported
reports cannot be used as evidence.

```sh
rigzen inventory --deployment rig.yaml
rigzen inventory --deployment rig.yaml --kind managed_sound --stage portable --state partial
rigzen inventory --deployment rig.yaml --stage deploy --state blocked
rigzen inventory --deployment rig.yaml --stage replacement --state unverified
rigzen inventory --deployment rig.yaml --html recovery.html
rigzen inventory --deployment rig.yaml --mcp
```

Each `managed_sound` row uses the logical key and device family. It adds
five stages to the summary, search and HTML view. Other row kinds have
no result for those stages.

| Stage | What the check establishes |
| --- | --- |
| `portable` | The standalone definition rebuilds from its own data. A QC that relies on the layout to bind an external program change is partial here. |
| `reconstruct` | Rigzen can construct this resolved sound in an empty simulated receiver and verify its native settings. |
| `reopen` | The isolated receiver can read back the simulated file at the intended position and compare the settings again. |
| `deploy` | The entire layout clears the simulated placement, profile, reconstruction and relationship checks. A protected destination holds all placements. |
| `replacement` | Confirmation on physical replacement hardware remains unverified. |

For example, a preset can require a logical H90 binding, reconstruct
successfully with that binding and still be blocked from placement.
The simulated checks leave the existing live, save and recall evidence
unchanged. Check `deployment.physical_blocker_count` and
[review configuration coverage](install.md#check-configuration-coverage)
for prerequisites and manual work. Keep the report private.

## Replay a native QC scene trial

The optional `native_scenes` list can stand alone or accompany the QC and H90 inputs. Each entry refers to the original private [scene probe](scene-map.md#test-a-native-scene-trigger). Keep the exact input name in the private manifest. Use the original isolation declarations, scene and trigger. Add `"footswitch": true` for a physical press and `"references": ["reference-1"]` when the original plan used saved program references.

```json
{
  "native_scenes": [
    {
      "qc": "qc-before",
      "playlist": "pedal-before",
      "map": "scene-map.yaml",
      "scene": "B",
      "probe_input": "Example MIDI Input",
      "xlr_disconnected": true,
      "headphones_off": true,
      "run": "scene-trial"
    }
  ]
}
```

Filter by `--kind native_scene` to see each result. Rigzen reconstructs the plan and checks its intent, all four QC observations, both H90 observations, MIDI window and final receipt. A duplicate observation or a host selection in the journal stops the replay. The report omits names, positions and input identifiers.

**Scene** records the observed QC change. **Live** describes the paired result. A silent run with an empty MIDI table is a control. A configured run needs one matching Program Change, the intended H90 transition and a receipt covering the observations to reach partial status. A legacy count-only receipt cannot meet that standard. A match in one window leaves the physical DIN path, cause and repeatability unverified.

## Interpret the results

Each workflow operation identifies its evidence or marks its scope as editorial. A count applies to the selected population only. Missing evidence leaves a check unverified. Review the following distinctions when choosing a next test.

- A QC microphone pair covers the measured original and one alternative for that channel. Complete menu verification has separate evidence. Hidden settings can be restricted to two measured values.
- QC routing separates supported working changes from saves. A transfer, collapse or unlink counts for persistence only if it was the final structural operation in a replayed session with a verified departure and return. A saved Normal selector cannot demonstrate an active Split.
- H90 side counts retain controller mappings by default. An explicit controller-free copy can increase the number of available placements. The pair matrix tests encoding offline.
- An H90 knob can report a successful offline `native_roundtrip` and a blocked save. Check `save_restriction` and `recall_check` for a known recall error at the offered value. A measured third point can also be working-only while the original pair has a save probe.
- Assigned H90 knob rows list draft actions separately from independent working edits. A complete group removal can still leave the knob read-only. Physical pedal response requires a controller test.

| Stage | Meaning in this inventory |
| --- | --- |
| Discover | The declaration or observation is present. |
| Understand | This path knows the control domain. A measured point has narrower scope. |
| Author | The named path accepts a definition or a change, within its stated scope. |
| Live | The editor can offer an adjustment for this input. Check activation, model prerequisites, active assignments and the fresh device state before use. |
| Scene | The QC editor offers individual scene changes for this block or parameter. H90 controls do not use QC scenes. |
| Reverse | A qualifying trial observed an adjustment and reversal on the specific target. A missing trial stays unverified. |
| Save | A partial H90 result covers one independently compiled and reversed probe. An actual creation row requires the separately observed saved file and preservation checks. |
| Recall | A complete match requires separate recall evidence and comparison with the audition. A partial match on an H90 saved control means this particular edit matched in a program with a discrepancy. The program itself fails strict recall. |

A supported state describes the named operation. Partial means the scope is narrower. Blocked identifies an unmet condition. Unsupported marks a missing product path. Unverified means these inputs have no qualifying proof. Inapplicable operations are excluded from the denominator.

For QC block parameters, shared and scene key counts are the named session lists. A parameter can exist without an editable key. Factory microphone selectors, asset selectors and coupled controls have their own constraints. The block row covers insertion. Use separate control and bypass rows for revision. Neither insertion nor a reversible working trial establishes saved or recalled behavior. Plugin declarations and initial bypass do not establish ownership.

Coupled settings have separate group rows because changing one selector can affect multiple stored parameters. A sidechain row describes a particular route option. Check both the option and its prerequisites before choosing a source.

For independent program files, query `--kind h90_assignment_binding` for
the registered controller bindings and their permitted endpoints. The
authoring stage is partial because each binding requires its matching
layout. The inventory keeps these rows separate from captured assignments,
unverified physical travel and live knob permissions.

For H90 library assignment rows, check `evidence.operations` for actions supported on the specific example. A vacant target may allow addition. Other entries distinguish replacement, removal of a single mapping, removal of the entire group and setting a knob as part of that removal. The inventory omits private endpoint values. Counts refer to targets and can include several actions for each target. A controller's physical response needs a separate test.

For chain edits, each row combines one layout with one operation. The trial covers a disconnected row or split. The actual tone still has to pass its own branch, scene, controller and route checks.

For H90 knobs, the inventory counts effect controls by example, side and address. Shared gain and bypass, native library choices, and controller assignments have separate groups. A reversible exercise alone need not enable routine edits. Check `exercise_only`, `activation`, `dependent_label` and `allowed_values` on the individual knob. A `save_restriction` can block a live save even if an isolated file edit passes. A `recall_check` identifies a precision or unstored timing field that deserves a separate check on recall. An inactive value may be writable without affecting the sound. A proposed position experiment starts read-only. If a fully replayed reversal on the identical example returned an unexpected menu display, the inventory marks the same starting point with `unconfirmed_object_grid` and omits that proposal. Its reversal remains visible and grants no edit permission. Replaying a successful measurement can establish a specific value on that selection. Unrecognized values, linked rates, assignments and incomplete saved fields stay restricted. A saved-example row describes only the edited effects. It adds no general permission to other examples.

## Find gaps and rerun

The `inventory_summary` and `inventory_query` MCP tools serve the same snapshot as the CLI. Supply paths only at startup. Search by name, control, ID or reason. Combine `kind`, `stage`, `state` and `search` as needed. A state requires a stage. Query pages contain at most 40 entries. Pass `next` as the following `offset`. A stage alone omits inapplicable rows.

A QC trial queue groups eligible IDs in sets of at most 16. It uses the same planner as isolated bypass verification. Models observed bypassed at insertion are held for review. Candidate IDs never authorize a request. Preview the actual trial on fresh vacant positions with the [QC procedure](qc-catalog.md), complete the reversals and add the qualifying journal to the manifest. Restart the report or MCP session after collecting new evidence, changing the build or switching firmware.

The `queue.h90` lists reference individual knob row IDs. The first three identify missing reversal evidence for editable knobs, exercise-only controls and position proposals. The last identifies editable knobs without a successful native save probe. These are independent checks. Use the [H90 control report](h90-native.md#exercise-and-restore-controls) for a fresh selection before considering a trial. Neither the list nor a prior reversal supplies an edit request.

The ten [roadmap areas](roadmap.md#capability-inventory) also cover work that cannot be enumerated by a model list. Their descriptions and next checks are maintained with the product. Counters are computed on each run. Untested combinations, external signal paths, controller response, recovery on a different rig and listening remain separate questions.
