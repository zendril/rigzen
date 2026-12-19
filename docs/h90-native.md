# Build H90 drafts from a private library

Choose one or two effects from a checked H90 library. Rigzen uses each example's actual settings and controller assignments, builds a new program and decodes it again. You can change the routing, program properties, effect settings and supported knobs. This check runs offline. It makes no selection, edit or save on the pedal.

## Find a starting effect

Use a [complete target archive](install.md#target-reads) and a private library from the same device and firmware. Keep both directories and the resulting YAML private. The library can contain user sounds. An example describes one saved configuration and makes no claim about factory defaults.

```sh
rigzen h90-library --verify LIBRARY
rigzen tone models --h90 --capture TARGET --h90-library LIBRARY
rigzen tone models --h90 --capture TARGET --h90-library LIBRARY --algorithm MicroPitch
```

Look in `native_library.effects`. The `A` and `B` counts show how many examples can be placed on each side. Each entry in `choices` gives a library `reference`, its original side, `usable_on`, the assignment count, `editable_controls` and `editable_assignments`. A library reference is a position in that directory. It has no MIDI or playlist meaning.

An example with controller assignments stays on its observed side. Legacy JSON effects also stay on that side because they can contain expression and HotSwitch settings even when the assignment list is empty. Other examples without assignments can be used on either side. A missing example cannot be replaced by a display profile or loose `.pgm90` file.

## Make a pair

Choose effects available on the requested sides. For example, when the library includes WeedWacker on A and MicroPitch on B, put this in `pair.yaml`.

```yaml
format: rigzen.h90.draft
version: 1
name: New pair
routing: parallel
program:
  mix_percent: 85
a:
  algorithm: WeedWacker
b:
  algorithm: MicroPitch
  settings:
    output_gain_db: -3.5
```

Omit B for Thru. To choose a specific example, add `reference: 3` under that side, replacing 3 with a listed reference. Without a selection, Rigzen finds examples that support the controls and assignments in the initial definition. It prefers the original side, then the fewest assignments and then the earliest compatible directory position. The normalized YAML records the selected program, side and SHA-256 digest. Reuse that YAML for subsequent changes. A changed reference stops compilation.

```sh
rigzen tone h90-draft pair.yaml --capture TARGET --h90-library LIBRARY
rigzen tone h90-draft pair.yaml --capture TARGET --h90-library LIBRARY --yaml
rigzen tone h90-draft pair.yaml --capture TARGET --h90-library LIBRARY --changes '[{"at":"layout","control":"routing","value":"series"},{"at":"b.settings","control":"output_gain_db","value":-2}]'
```

The CLI leaves the input file untouched. Save the returned `yaml` in your private definition. Use a whole-side replacement at `layout` to pick a different effect or reference. Repeating an identical revision returns `changed: false` and `native_changed: false`.

Program settings and controller targets start from the [standalone program profile](h90.md#set-program-and-effect-properties). For each effect, Rigzen keeps its original payload, ordered assignment records and observed side properties except for explicit, supported changes. A sparse example can omit settings. Rigzen preserves those omissions unless the definition supplies a supported value.

## Adjust a knob or an existing assignment

Use a control name and its exact domain from the chosen example's `editable_controls`. A control can depend on tempo mode, a linked value or an assignment. Rigzen leaves such controls out unless it can encode an independent change. Revisions stay on the pinned example even if a different example could accept the edit.

The display profile marks numeric ranges obtained from H90 firmware 1.13.3.91 under `working_ranges`. For example, a compatible Hall reference can expose Mod Level, and a compatible Wormhole reference can expose Warp Bass. A unit of `raw` means to enter the number in the listed range without converting it to a percentage, time or gain. An observed range alone grants no permission to edit the working pedal.

Check `editable_assignments` separately. A listed assignment allows a replacement of the same kind on the same target. Depending on the entry, you can set an expression range, a HotSwitch 2 endpoint or a listed MIDI CC and its range. Endpoints run from 0 to 1. Reversed expression ranges are valid. Adding, removing or reordering assignments is unsupported.

For example, if the chosen Room A reference lists Mix as an editable control and Diffusion as an editable expression assignment, a revision can contain both changes.

```json
[
  {"at":"A","control":"Mix","value":24},
  {"at":"a.assignments","control":"Diffusion","value":{"expression":[1,0]}}
]
```

Use the array as `--changes` or as the assistant's `changes` argument. The result counts `preserved_assignments` and `changed_assignments` on A and B relative to their references.

## Use an offline assistant

```sh
rigzen tone mcp --h90 --capture TARGET --h90-library LIBRARY
```

Use `h90_models` for choices and `h90_draft` with `native: true`, the inline definition and optional changes. Only the operator supplies paths at startup. Both interfaces check the full revision before returning an updated definition. The ordinary standalone program checker and pair trial reject library references. A native draft cannot request `reviewed: true`.

## Check coverage

```sh
rigzen tone h90-regression --capture TARGET --h90-library LIBRARY --expect-algorithms 75
```

The count excludes Thru. With a library, both the target directory and the native regression must meet the expected count. The regression builds each available side in a series pair, changes it to parallel, revises the mix and effect gain and checks a repeated revision. It simulates reassignment of program and effect IDs while checking the exact algorithm references and every preserved assignment. It also exercises supported control and assignment changes. This samples pairings and reports each side separately. The results establish local encoding and readback only. Pedal acceptance, recall and listening require independent evidence.

## Read the private library

On Windows, close other H90 clients. Keep monitoring muted and the pedal idle. Use a fresh folder for each read. The second command requests up to four examples per effect, which can improve coverage on both sides. Neither command selects or imports a program.

```sh
rigzen read h90 --playlist --target --out TARGET
rigzen h90-library --device --examples-per-algorithm 4 --out LIBRARY
```

The library directory includes user programs. It is separate from the active 99-position playlist. Keep the original private library alongside the definition so the pinned examples remain available.

The number of examples affects what the assistant can offer. On one H90 running 1.13.3.91, requesting up to four examples found 168 programs and gave 269 distinct editable knobs across 49 algorithms. Requesting up to eight found 323 programs and gave 289 knobs across 52 algorithms. Both libraries covered all 75 algorithms. The larger library provided 72 algorithms on A and 64 on B. For an effect with no editable knob, choose an existing sound, adjust its supported shared settings or change the routing.

## Save a reviewed draft

Use a clean, uniquely identified starting program with verified recall support. If the pedal shows an edit marker, preserve any edits first. Check the destination against both the current inventory and your own reservations. An INIT title alone cannot establish a free slot.

```sh
rigzen h90-library-create pair.yaml --library LIBRARY --playlist TARGET --slot N --simulate
rigzen h90-library-create pair.yaml --library LIBRARY --playlist TARGET --slot N --stage REVIEW
```

Review the source, target, INIT aliases, algorithms, routing and proposed assignment changes. Approval covers one import at one position. Reopen the same review unchanged. The following operation is persistent. Use it only with an approved `create_id`, isolated monitoring and no unsaved edits.

```sh
rigzen h90-library-create pair.yaml --library LIBRARY --playlist TARGET --slot N --stage REVIEW --execute --approve CREATE_ID --muted --confirm-clean --out CREATE
rigzen h90-library-create pair.yaml --library LIBRARY --playlist TARGET --slot N --verify CREATE
```

The import leaves the original program selected. Rigzen compares the saved file, the slot-change notification, the working program and the other 98 slots. The pedal can assign fresh program and effect IDs and use a measured alignment variant. Rigzen rebuilds the expected file with those identities and checks it against the original readback. Save verification alone supplies no recall evidence.

## Recall and return

Use a physically isolated MIDI setup with channel 1 mapped linearly, PC 0 selecting position 1. First review the requested selection offline. The execution sends one Program Change. It requires a fresh match to the reviewed playlist and working state. The return has its own review. Replace ORIGINAL with the starting position and use the same post-import archive throughout the pair of selections.

```sh
rigzen h90-select pair.yaml --library LIBRARY --playlist CREATE/after --slot N
rigzen h90-select pair.yaml --library LIBRARY --playlist CREATE/after --slot N --execute --selection-id SELECT_ID --muted --confirm-clean --confirm-pc-map --out SELECT
rigzen h90-select pair.yaml --library LIBRARY --playlist CREATE/after --slot N --verify SELECT
rigzen h90-select pair.yaml --library LIBRARY --playlist CREATE/after --slot ORIGINAL --return-trial SELECT
rigzen h90-select pair.yaml --library LIBRARY --playlist CREATE/after --slot ORIGINAL --return-trial SELECT --execute --selection-id RETURN_ID --muted --confirm-clean --confirm-pc-map --out RETURN
```

An outward recall verifies program identity, both sides, routing and the unchanged playlist. Read `working.knobs` for per-control results. A precision match compares the saved number at the pedal's single-precision representation. Unmapped controls and differences stay visible. The `working.controller_records` check compares the side, target, source and endpoints. It cannot establish how an expression pedal or external MIDI controller behaves. An incomplete comparison does not qualify a program for ordinary live editing.

Some knobs also store a position or rhythmic subdivision. Rigzen checks each stored field separately. For example, a knob can read 30 in both places while its saved position is 0.625 and its working position is 0.25. Its `scalar_status` is `exact`, its `linked.position.status` is `mismatch`, and the whole control counts as a mismatch. A missing position is `unmapped`. The `scalar_matches` and `linked_mismatches` totals can therefore include the same knob. These diagnostic results never enable a write.

## Try a reversible Hall edit

After an outward recall, a compatible Hall A with Thru in series can take a single working change to Mod Level. Use the same pinned definition as the save and recall. It must specify the initial Mod Level explicitly. Rigzen checks the exact assignment layout, all ten knobs, 39 properties and 12 controller targets. This trial requires two matching assignment records and an unassigned Mod Level. The accepted working values are whole numbers from 1 to 100.

The example starts at 25. Keep monitoring muted throughout. Review the requested change and its `edit_id` before executing. The three calls below preview, apply and verify the change.

```sh
rigzen h90-library-edit hall.yaml --library LIBRARY --selection SELECT --level 50
rigzen h90-library-edit hall.yaml --library LIBRARY --selection SELECT --level 50 --execute --approve EDIT_ID --muted --out FORWARD
rigzen h90-library-edit hall.yaml --library LIBRARY --selection SELECT --level 50 --verify FORWARD
```

After the first change, add `--first-edit FORWARD`. The only permitted requests are the same value or the exact original value. To check the repeat, preview 50 with that option and use the resulting ID for execution. A fresh matching read sends zero changes and creates no output directory. Each reversal also needs its own approval.

```sh
rigzen h90-library-edit hall.yaml --library LIBRARY --selection SELECT --first-edit FORWARD --level 25
rigzen h90-library-edit hall.yaml --library LIBRARY --selection SELECT --first-edit FORWARD --level 25 --execute --approve REVERSE_ID --muted --out REVERSE
rigzen h90-library-edit hall.yaml --library LIBRARY --selection SELECT --first-edit FORWARD --level 25 --verify REVERSE
rigzen h90-select hall.yaml --library LIBRARY --playlist CREATE/after --slot ORIGINAL --return-trial SELECT --forward-edit FORWARD --reverse-edit REVERSE
```

The last command previews the return. Append `--execute --selection-id RETURN_ID --muted --confirm-clean --confirm-pc-map --out RETURN` after reviewing it. The H90 can still show an edit marker at 25. This return requires both original receipts, matching events, unchanged assignments and saved files, the restored knob position and a fresh matching working state. A missing receipt or an unrelated edit blocks the return. This operation never saves the working change.

## Interrupted operations

If delivery stops, keep the whole journal. Never resend an uncertain import or selection. When the original response is present but the independent archive is missing, inspect the pedal and collect a separate complete target read in the missing `after` directory without changing programs. Run the corresponding offline `--verify` command. Recovery checks the original intent, candidate where applicable, notifications and both archives. A recovered observation is labeled separately. An existing receipt must match exactly. A missing or contradictory notification leaves the outcome unresolved.

## Repeatable hardware checks

Add `--cases SERIES` to the offline library regression command to create numbered, pinned YAML drafts in a new directory. The planner balances effects across compatible sides and alternates routing for pairs. It checks effect gain changes and unchanged repeats. A case number never selects a playlist slot. Review each definition and choose its destination independently. No device access or allocation occurs when generating the files.

For `SERIES/01.yaml`, use `SERIES/01-create`, `SERIES/01-select` and `SERIES/01-return` as the three live journal directories above. Keep the separate review directory. Use `SERIES/01-return/after` as the target for case 02 and continue in order. Adjust the count to the number of completed cases. This example checks a complete 38-program series offline.

```sh
rigzen h90-library-audit --playlist TARGET --library LIBRARY --series SERIES --count 38 --expect-algorithms 75
```

The audit replays each draft and its journals against the preceding return. It checks every preservation boundary and separates observed knob and controller values from unresolved fields. Listening, alternate pairings and real-time editing need their own tests.

### Observed results on 1.13.3.91

On Windows, 38 reviewed saves and recalls covered the 75 algorithms plus Thru in 19 series and 19 parallel programs. Each save preserved the other 98 positions. Every selection preserved all 99. Two imports and two outward selections needed separate verification from the original notifications and independent reads. No uncertain operation was repeated.

All 75 requested effect input gains and all 18 explicitly set algorithm knobs matched the independent working reads after recall. The remaining differences concern settings inherited from the examples.

| Working comparison after recall | Observed result |
| --- | --- |
| Knobs | 763 exact and 128 matching at device precision. All knobs matched on 30 of 38 programs. |
| Scalar differences | 11 on Glitch and GrainMod. |
| Linked position differences | Four on Head Space, Instant Flanger and Instant Phaser. |
| No verified saved field | VocalShift Solo A, B and C, TriceraChorus Env Mix and Looper Play Speed. |
| Controller records | All 311 matched. This checks stored assignments without exercising a pedal, footswitch or controller. |

The comparison also matched 1,475 properties and 456 controller targets. The general performance reader reported 327 unresolved entries, including assignment interpretations. The audit keeps them separate from the raw record checks. No listening test was performed.
