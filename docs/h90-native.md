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

A side with no mapping-preserving reference can sometimes use a new copy with its controllers removed. Look for `without_controllers_on` on the specific choice. Set the reference explicitly on the listed destination side. For example, if example 12 permits a copy to B, use the following bank in a draft.

```yaml
b:
  algorithm: Mod Delay
  reference: {without_controllers: 12}
```

The draft pins the source program, side and digest. Check `controller_free_copies` and the removal counts before approving a creation. The original retains all its controllers. A copy drops all recognized controller records and embedded endpoints. It accepts shared effect settings only. Unknown layouts, partial endpoint pairs and attempts to override knobs or assignments fail. Ordinary reference selection never removes mappings.

## Make a variation from a saved H90 program

Use a complete target archive with the 99 saved programs and effect directory. Pick a unique source and a fresh name. This operation uses saved settings only. Preserve any unsaved working edits before selecting another program.

```sh
rigzen tone h90-adopt --capture TARGET --slot 12 --name "Room study" --yaml > study.yaml
rigzen tone h90-draft study.yaml --capture TARGET --h90-library TARGET/manifest.json
rigzen tone mcp --h90 --capture TARGET --h90-library TARGET/manifest.json
```

The manifest opts into playlist references. With that input, `h90_adopt` accepts `slot` and `name`. Pass the returned YAML to `h90_draft` with `native: true`. Keep the source archive alongside the private draft. INIT, ambiguous references and programs that cannot be rebuilt exactly are refused. The original program must match in full before renaming. Adoption sends nothing to the pedal and supplies no recall evidence.

An offline check with a verified 99-program archive adopted all 98 populated programs and refused the remaining INIT. For each populated program, changing the route preserved controller assignments. A repeated revision made no further change. Each variation passed a simulated creation in a private copy of the playlist. A later archive had all 99 programs populated. Each passed adoption, a routing change with assignments intact and a repeat with no further change. There was no vacant program for a simulated creation in the second archive. Both archive checks ran offline.

An inherited `tempo_bpm` retains a saved value between the ordinary BPM steps. To change the tempo, supply a valid numeric BPM. A `thru_b` marker can preserve a nondefault Kill Dry setting on Thru when B is omitted. Keep inherited markers and source references intact. Rigzen verifies them against the original archive. For a separate [creation review](#save-a-reviewed-draft), provide the original `TARGET/manifest.json` as the library and a fresh verified playlist for the destination.

## Resolve a pinned program

For the variation above, use the checked archive once to resolve both pinned effects, including any inherited tempo or Thru properties.

```sh
rigzen tone h90-resolve study.yaml --capture TARGET --h90-library TARGET/manifest.json --out accepted.yaml
rigzen tone h90-rehearse accepted.yaml --receiver replacement
```

For a library draft, use the complete pinned YAML returned by `h90-draft` with the same `--capture` and `--h90-library` inputs. An offline H90 assistant can use `h90_resolve` with its preloaded library. An ordinal alone cannot identify the accepted sound. A protected selector or measured position requires the checked working history.

Resolution preserves the stored values and controller records. A private library can contain layouts that Rigzen can copy but cannot reconstruct independently. Missing saved object bindings, unknown assignment sources or unverified algorithm variants block export. Keep the draft and its library in that case. See [independent H90 programs](h90.md#keep-an-independent-h90-program) for supported revisions and simulation limits.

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

For a library example with `bypass_editable: true`, add `bypass: true` or `bypass: false` under that side's `settings`. The example must contain an unassigned integer bypass field with a known active or bypassed state. The standalone program and ordinary draft formats retain their own settings.

## Adjust a knob or an existing assignment

Use a control name and its exact domain from the chosen example's `editable_controls`. A control can depend on tempo mode, a linked value or an assignment. Rigzen leaves such controls out unless it can encode an independent change. Revisions stay on the pinned example even if a different example could accept the edit.

Some libraries contain more than one native layout for the same algorithm. For example, a Rotary reference with the alternate modulation controls can offer Mix, Tone, Depth Mod and Speed Mod. It must match that layout's controller records and selectors. Its modulation rate and source stay locked. TriceraChorus can offer Env Rate independently of Env Mix. Looper can offer Filter and Loop Decay Rate without changing its transport, speed or expression mapping.

For a library control with `encoding: object_integer` and `domain.kind: choice`, supply the exact label from `domain.choices` or its zero-based integer index. For example, a compatible PolySynth reference accepts `Wave 1: Triangle` or `Wave 1: 4`. Revisions preserve the native integer type. The working editor uses the index and checks the menu again after recall.

The display profile marks numeric ranges obtained from H90 firmware 1.13.3.91 under `working_ranges`. For example, a compatible Hall reference can expose Mod Level, and a compatible Wormhole reference can expose Warp Bass. A unit of `raw` means to enter the number in the listed range without converting it to a percentage, time or gain. An observed range alone grants no permission to edit the working pedal.

Check `editable_assignments` and `addable_assignments` on the exact library example. An entry with a verified current source can support replacement of the same kind on the same target. Depending on the entry, you can set an expression range, a HotSwitch 2 endpoint or a listed MIDI CC and its range. Endpoints run from 0 to 1. Reversed expression ranges are valid. Preserve the order and bytes of every unrelated assignment.

For a vacant target, check `kind` or `kinds` before choosing a source. For example, when Hall A lists Mix as an expression destination, add a reversed range with the following revision.

```json
[{"at":"a.assignments","control":"Mix","value":{"add":{"expression":[1,0.25]}}}]
```

For an assigned target, use `{"remove":true}` for one verified record or `{"remove_all":true}` for an explicitly listed group. A group must be removed as a unit. Where `setting_after_removal` gives a domain, you can set the knob in the same revision. Use `{"restore":true}` on the assignment to recover the reference. Restoring a removed mapping clears the knob override made possible by the removal. A simultaneous change to that knob is rejected in either order. Repeating the same draft change leaves the result unchanged. These operations revise a private draft. The live pedal still protects assigned knobs.

Check the exact side and pinned reference before offering a knob change. For example, removing a supported Polyphony Delay A mapping keeps its delay value and subdivision together. Other mappings such as a reviewed Plate Size can allow an explicit whole-number setting in raw units during removal. Omit the setting to keep the original decimal precision.

Across the 38 archived pairs, 18 more assigned knobs passed an offline removal and 12 previously removable knobs passed a simultaneous setting change. Each draft repeated without a change, restored the original program exactly and repeated that restoration. Physical controller response remains untested.

On the 1.13.3.91 library, the offline inventory grew from 15 to 261 assignment targets. Of those, 199 allow individual removal, 55 allow group removal and seven allow addition. Replacement is available on 15 targets and 112 offer a knob change with removal. These actions can overlap. Check the exact example and side before offering a change.

For example, a compatible Hall A can offer High Level expression and Size HotSwitch 2. Each replacement requires one matching controller record and matching endpoints in the effect payload. Rigzen rechecks both after changing the endpoints. A missing field, an additional assignment on that target or a different controller blocks the replacement. Editing the assignment leaves the assigned knob's value alone.

On Windows with firmware 1.13.3.91, one Hall and Thru draft changed the Size HotSwitch 2 endpoint and both endpoints of the High Level expression range. A single import to a verified inactive INIT preserved the other 98 saved programs and the working selection. A separate recall matched both replacement records, their endpoints and all ten Hall knobs. The return restored the starting working data. This tests what the H90 stored and recalled. Physical expression and footswitch response remain untested.

If the chosen Room A reference lists Mix as an editable control and Diffusion as an editable expression assignment, a revision can contain both changes.

```json
[
  {"at":"A","control":"Mix","value":24},
  {"at":"a.assignments","control":"Diffusion","value":{"expression":[1,0]}}
]
```

Use the array as `--changes` or as the assistant's `changes` argument. The result counts `preserved_assignments` and `changed_assignments` on A and B relative to their references.

### Make a separate draft from an assigned working control

In `h90-live` or the session’s `h90_controls`, find the exact side and control under `read_only_controls`. The `assignment_draft` entry lists the actions available for this pinned example. The assigned knob remains protected on the pedal. If `preserve` is the only action, `reason` explains why the controller cannot be edited. Resolve interrupted or protected work first. Any net working changes must also pass the ordinary native projection.

For example, use this request only when the selected effect lists Diffusion with a replaceable expression mapping.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --assignment-draft '{"name":"Room pedal","side":"A","control":"Diffusion","assignment":{"expression":[1,0.25]}}'
```

Pass the same request object to the session’s `h90_assignment_draft` MCP tool. Include each existing `--history` entry in the CLI command. Choose a different name. Check the offered action before supplying `assignment`.

| Action | Request |
| --- | --- |
| Keep the selected mapping | `{"preserve":true}` |
| Replace a single verified mapping | Use the same shape as `current`, with the supported range or HotSwitch endpoint |
| Remove one mapping | `{"remove":true}` |
| Remove the complete group | `{"remove_all":true}` |
| Restore the pinned mapping | `{"restore":true}` |

When `setting_after_removal` is present, include a numeric `setting` or an exact choice label next to `assignment` to set the knob during removal. Other settings and controller records are preserved. Review the returned `yaml` as a new private definition. For an assignment edit, `assignment_restore.yaml` is a checked inverse that restores the reference mapping and clears the knob change enabled by removal. No file or device is written. The MCP request cancels a pending edit preview. Use the separate [save review](#save-a-reviewed-draft) if you decide to keep the new program.

## Use an offline assistant

```sh
rigzen tone mcp --h90 --capture TARGET --h90-library LIBRARY
```

Use `h90_models` for choices and `h90_draft` with `native: true`, the inline definition and optional changes. Only the operator supplies paths at startup. Both interfaces check the full revision before returning an updated definition. The ordinary standalone program checker and pair trial reject library references. A native draft cannot request `reviewed: true`.

## Check coverage

The pair matrix reports `independently_rebuildable_pairs` and `example_dependent_pairs` separately. The counts describe the particular source examples selected for the run. Earlier library regression totals alone cannot establish independent reconstruction.

```sh
rigzen tone h90-regression --capture TARGET --h90-library LIBRARY --expect-algorithms 75
```

Add `--all-pairs` to check every ordered A/B combination in the selected library. With `--expect-algorithms 75`, both sides must contain the same 75 algorithms. The matrix prefers mapping-preserving examples and reports how many pairs require an explicitly unmapped copy. Each pair runs through series and parallel native encoding, simulated identity reassignment and an unchanged repeat. This test uses one source per algorithm on each side and sends nothing to the device.

One paired-side capture on H90 firmware 1.13.3.91 provided 73 algorithms on A and 65 on B with original mappings. All 63 in the intersection could use either side directly. With explicit copies for the remaining 12, the regression checked all 5,625 ordered pairs in both routes, including repeated algorithms. Of those pairs, 4,745 retained all mappings and 880 needed one or more unmapped copies. These results describe the tested library. Run the matrix on a different archive to determine its coverage.

The count excludes Thru. With a library, both the target directory and the native regression must meet the expected count. The regression builds each available side in a series pair, changes it to parallel, revises the mix and effect gain and checks a repeated revision. It simulates reassignment of program and effect IDs while checking the exact algorithm references and every preserved assignment. It also exercises supported control and assignment changes. This samples pairings and reports each side separately. The results establish local encoding and readback only. Pedal acceptance, recall and listening require independent evidence.

An earlier replay of 38 recalled programs found 217 knob readings with controller assignments. All 217 could retain their assignments in a draft. Of these, 86 allowed a single removal and 18 required removing the whole group. Rigzen could restore all 104 and adjust the underlying knob in 17 cases. Five offered a replacement mapping. These are independent capabilities. The regression checked 574 requests, including 120 expected refusals. It made no physical controller measurements.

In the expanded replay, 102 assigned controls allowed removing one mapping and 20 required removing the complete group. All 122 allowed restoration. Of these, 29 also allowed an explicit knob change after removal. The other 95 of the 217 assigned readings remain limited to preserving the mapping. These checks use a draft. They grant no live control of an assigned knob.

The `native_library.assignments` totals count distinct replacement controls by algorithm and side. Use `by_example` to check all controller targets on each pinned reference. The regression tries every listed addition type, removes single records and complete groups, changes eligible knobs after removal and checks replacement endpoints. It repeats each revision and restores the exact native reference twice. When the first endpoint already matches a knob, the regression also tests the other endpoint.

For the library with 261 targets, the regression verified 409 unchanged repeats and 409 exact restorations. It tested 12 ways to add a controller on seven vacant targets, 199 single removals, 55 group removals and 15 replacements. All 112 knobs offered after removal changed independently. The controller checks run on copies and send no device requests.

## Read the private library

On Windows, close other H90 clients. Keep monitoring muted and the pedal idle. Use a fresh folder for each read. The second command requests up to four examples per effect, which can improve coverage on both sides. Neither command selects or imports a program.

```sh
rigzen read h90 --playlist --target --out TARGET
rigzen h90-library --device --examples-per-algorithm 4 --out LIBRARY
```

Use `--both-sides` together with a positive example count to look for both A and B examples. The reader keeps the ordinary sample first and adds missing sides when available. This can increase the number of programs read. A directory may have examples on only one side for some algorithms. Verify the placements offered by `tone models` for this archive.

The library directory includes user programs. It is separate from the active 99-position playlist. Keep the original private library alongside the definition so the pinned examples remain available.

The number of examples affects what the assistant can offer. Two libraries collected from one H90 running 1.13.3.91 covered all 75 algorithms. The offline regression found the following independent draft controls and assignment replacements.

| Examples requested per algorithm | Programs | Editable knobs | Algorithms with knobs | Assignment targets |
| --- | ---: | ---: | ---: | ---: |
| Up to four | 168 | 335 | 49 | 7 |
| Up to eight | 323 | 376 | 52 | 8 |

The larger library provided 72 algorithms on A and 64 on B. The regression checked unchanged revisions for all 376 controls and exact reversals for the eight assignment targets. For an effect with no editable knob, choose an existing sound, adjust its supported shared settings or change the routing.

CLI and MCP agreed on all 571 choices from the larger library. Some examples could be used on either side, giving 626 combinations of example and side. An offline MCP check exercised both ends of the ranges and repeated the resulting revisions for 2,289 combinations of example, side and knob, including 405 menu controls. It also covered 570 bypass settings and 27 assignment replacements across the examples.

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

An outward recall verifies program identity, both sides, routing and the unchanged playlist. Read `working.knobs` for per-control results. A precision match compares the saved number at the pedal's single-precision representation. Unmapped controls and differences stay visible. The `working.controller_records` check compares the side, target, source and endpoints. It cannot establish how an expression pedal or external MIDI controller behaves. The working editor checks each proposed control separately after recall.

### Audition the same saved program again

After a verified return to the original position, take a fresh clean playlist archive. It must match the return exactly. Keep the original selection, each ordered working journal and the return beside one another with their attempt records. Use the same draft, library and saved position. The following commands preview a new audition after an edit and its verified restoration, then verify the new selection once separately approved and delivered.

```sh
rigzen h90-select pair.yaml --library LIBRARY --playlist FRESH --slot N --after-return RETURN --previous-selection SELECT --previous-history EDIT --previous-history RESTORE
rigzen h90-select pair.yaml --library LIBRARY --playlist FRESH --slot N --verify NEXT
```

Omit the history flags if there were no working revisions. Include every journal in order when there were changes or exercises. A stopped position test requires its checked repeat, two independent reads and a complete separate restoration. If the repeat is missing from a single forward exercise, Rigzen can verify a closed session from the original delivery record and notification, any retained snapshot, two matching full reads and a final, complete restoration using the exact planned inverse. Keep both full reads and the original journals. The interrupted exercise grants no settings in the next session. A discarded edit or uncertain delivery cannot start another audition.

Review the new selection ID. To deliver that single Program Change, repeat the preview with `--execute --selection-id NEW_ID --muted --confirm-clean --confirm-pc-map --out NEXT` under the same isolation requirements. Use a new sibling folder. Keep its private `previous-audition.json` and the original journals intact. Rigzen replays earlier evidence when verifying, opening `h90-live --selection NEXT`, building an inventory or checking a profile. Start with no new history and repeat any required exercises. For the return use `--playlist FRESH --slot ORIGINAL --return-trial NEXT` and include only the new session's ordered `--live-history` entries. The chain supports up to 16 prior returns. Each prior return leads to just one new selection ID.

If a repeated selection stops with a shortened working notification, **do not resend it or edit the selected program**. Keep all original evidence, including the failed events. If the pedal is still untouched and isolated, retain a separate fresh full archive in a sibling folder with `rigzen read h90 --playlist --target --out RECHECK`. Preview a return to the original position offline.

```sh
rigzen h90-select pair.yaml --library LIBRARY --playlist NEXT/before --slot ORIGINAL --return-trial NEXT --return-after-incomplete-feedback --recheck RECHECK
```

This requires a previously verified round trip with the same draft, slots and exact clean archives. The stopped selection must have its original attempt claim, no result and no edits. The working notification must fail its checksum with only internal omissions, and the property notification must match exactly. Both full reads must match the earlier clean destination, including all 99 saved files. Review the failed feedback and the new return ID. To approve that single return, repeat the preview with `--execute --selection-id RETURN_ID --muted --confirm-clean --confirm-pc-map --out BACK`. The two fresh checks must still match before delivery. Keep both one-shot claims and use `--verify BACK` on the preview command for offline verification. Even after an exact clean return, `outward_feedback_verified` and `outward_recall_verified` remain false. This recovery grants no edit, save, retry or further audition.

Some knobs also store a position or rhythmic subdivision. Rigzen checks each stored field separately. For example, a knob can read 30 in both places while its saved position is 0.625 and its working position is 0.25. Its `scalar_status` is `exact`, its `linked.position.status` is `mismatch`, and the whole control counts as a mismatch. A missing position is `unmapped`. The `scalar_matches` and `linked_mismatches` totals can therefore include the same knob. These diagnostic results never enable a write.

## Refine a recalled sound

Start from a verified outward [recall](#recall-and-return) on the same pedal. Keep the selection journal, library and subsequent revisions private. Discovery, previews and journal verification work offline. On Windows, only an approved execution opens the MIDI ports. Keep monitoring isolated and other MIDI clients closed.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT
```

Use `controls` to find the exact side, label, unit, limits, step, last verified value and original value. Check `protected` before requesting a change. The display string, current position and original position are separate fields. A `probe` is a suggested test value from the original state. Check the direction and magnitude before approving it.

For `mode: choice`, use the zero-based index in `choices`. The first choice has value 0. For example, if a PolySynth side lists Wave 1 with choices Saw, Square, Wide Pulse, Narrow Pulse and Triangle, a change to 2 selects Wide Pulse. Check `current_label` on readback. A selector must have the complete reviewed menu in the same order, a matching saved integer and no assignment. Rigzen sends a single typed integer and checks the returned index and menu. It rejects fractional or out-of-range requests before delivery.

Check the exact spelling of Quant on each effect. The Diatonic and Quadravox menus use `Off,On`, while Quadravox+, VocalShift and VocalShiftMIDI use `off,on`. Additional selectors include MicroPitch Shape, Sculpt Stereo Mode and SP2016 Reverb ReverbType. VocalShift Quant Error takes whole cents. Cosmic Web AutoRetrig takes whole dB. Check `controls` on the selected example before proposing any of these.

The `knobs` counts cover the observed effect-specific knobs on both sides. Check `read_only_controls` for the remaining knobs and any unavailable gain or bypass. Each entry includes a reason and assignment count. A mismatch also shows the saved value and linked fields when available. When a unique assigned target passes the library's source and endpoint checks, `assignment.current` shows the verified binding. Other assignments retain their count without guessing a source.

Most times and rates linked to rhythmic subdivisions remain read-only. A few unsynced controls offer a [single position trial](#measure-a-legacy-display-knob) when the saved and working fields agree. Rigzen requires the dormant subdivision to stay unchanged. A supervised SP2016 Reverb exercise returned the requested pre-delay and also changed that subdivision. The comparison stopped the exercise before another edit.

On older delay controls, Delay A, Delay B, Delay D and Rev Delay A in milliseconds require the saved effect, algorithm payload and working mode to agree that tempo sync is off. An unverified domain, controller mapping or missing saved field can block one knob while unrelated controls remain editable. Feedback and transport actions remain excluded. A read-only display or list of choices supplies no write permission.

For example, if both input gains are available, write a private revision such as `quieter.yaml`.

```yaml
operation: change
changes:
  - {side: A, control: input_gain_db, value: -2.5}
  - {side: B, control: input_gain_db, value: -1.5}
```

Preview the exact steps. Use the returned `edit_id` only for that revision. Keep each nonempty revision in its own folder.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --revision quieter.yaml
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --revision quieter.yaml --execute --approve EDIT_ID --muted --out EDIT
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify EDIT
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --history EDIT --revision quieter.yaml
```

A matching revision has zero steps. Executing that preview checks the pedal again without sending any edits or adding a history entry. Otherwise Rigzen compares the fresh observation with the reviewed state, checks the feedback and independent working read after each change, then compares all 99 saved programs. A manual change stops delivery. Inspect the pedal and journal before proceeding. Never resend an uncertain write.

For the next adjustment, include each `--history` folder in order. Use `--changes` with a JSON array in place of a revision file for a single conversation turn. Gain uses tenths of a dB and bypass uses 1 for bypass, 0 for active. Display entry accepts whole numbers. Restoration checks the original value and position, including fractional values hidden by the display. Some bipolar settings and the nonlinear attack control need the original number to avoid position rounding. A remaining difference blocks departure even if the displayed text matches.

### Keep changes made by hand

After moving a knob yourself, take an observation before requesting more edits. This operation reads the H90 without adjusting it. Include the resulting folder in history.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --history EDIT --refresh OBSERVED
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --history EDIT --history OBSERVED
```

Check `manual_controls` for the prior approved and current settings. Rigzen can adjust other controls. It blocks conflicting changes, full restoration, automated exercises and departure while manual edits remain protected. Return those knobs to their exact approved settings by hand and refresh to release them. Unrecognized changes and differences in routing, assignments or saved files require inspection. Every execution still checks the pedal again.

### Keep one private definition

Run the discovery command with the accepted history. Store its `tone.yaml` field in the private sound library. It contains the pinned starting program and only settings that differ from that program. `tone.definition` is the equivalent JSON. Use this file with `h90-select` to recall the original saved program. Applying the desired settings still needs a separate review.

```sh
rigzen h90-live sound.yaml --library LIBRARY --selection SELECT --audition
```

Include the current history if you are already editing. A complete definition returns omitted session edits to their original values, preserving protected manual adjustments. For incremental changes, use a revision instead. Keeping a tone file or changing the working sound leaves the pedal's saved program untouched.

### Accept working settings offline

Use the complete `rigzen.h90.live-tone` from the current history as `sound.yaml`. Include all edits and refreshes in order. The first command previews the proposed independent program, the net changes, protected hand edits and a `review_id`.

```sh
rigzen tone h90-resolve sound.yaml --h90-library LIBRARY --selection SELECT --history EDIT --history OBSERVED
```

Review every change. A separately authorized [refresh](#keep-changes-made-by-hand) must then confirm the same working data and saved playlist without writing anything. Append its journal, shown as `RECHECK`, and supply the prior review ID.

```sh
rigzen tone h90-resolve sound.yaml --h90-library LIBRARY --selection SELECT --history EDIT --history OBSERVED --history RECHECK --accept REVIEW_ID --out accepted.yaml
rigzen tone h90-rehearse accepted.yaml --receiver replacement
```

The live assistant offers the same review through `h90_resolve` with `tone_yaml`. After the separate refresh, repeat with `accept` set to the review ID. Resolution itself only reads the recorded state. It cancels any pending assistant edit. A mismatched tone, stale review, unexplained control change, working-only measurement or unsupported save precision blocks acceptance.

Version the accepted file privately. Accepting a hand adjustment into this file leaves its protection on the working pedal intact. A physical save still has all its original checks and requires separate approval.

### Work with an assistant

Start a session for one verified selection. Omit the last three options for an offline session.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --mcp --allow-edits --muted --out SESSION
```

Ask the assistant to read `h90_controls`, then call `h90_preview` with `changes`, a full `tone_yaml`, or `restore: true`. Only an attached session offers `h90_apply`. It accepts the latest reviewed `edit_id` once. Successful changes become numbered revision folders. Matching revisions consume no folder. The assistant cannot choose paths, switch programs or save. After a delivery error, inspect the stopped session before reopening it.

After a manual adjustment, use `h90_refresh` in an attached session. It checks the pedal, cancels pending approval and adds a numbered observation to the journal.

### Exercise and restore controls

Let Rigzen build the exercise from the selected program. Start with the exact recalled sound. Preview the complete list of controls and reversals. Each eligible effect knob on A and B contributes one proposed change, one repeat check and one return to its starting value. This excludes effect gains, bypass, protected controls, controller assignments and transport commands.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --exercise-knobs
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --exercise-knobs --execute --approve EDIT_ID --muted --out TEST
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify TEST
```

The first and third commands are offline. The middle command needs an isolated pedal and separate approval of the preview. In MCP, use `h90_preview` with `{"exercise_knobs":true}` for the same plan. Keep `TEST` in the history for the return. A mismatch stops the exercise. Inspect the recorded steps and an independent readback. Never resend an uncertain edit.

Use `operation: exercise` in the revision document for a reversible check starting at the original working values. Each proposed change must differ. Rigzen observes the new value again, checks that a repeat needs no write, then reverses the change and compares the full working data before advancing. This tests control response and preservation. It does not test sound quality.

For an ordinary adjustment use a separately reviewed `--restore`. Append each verified revision to the return preview, including the restoration. A single complete exercise needs only its own folder.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --history EDIT --restore
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --history EDIT --restore --execute --approve RESTORE_ID --muted --out RESTORE
rigzen h90-select pair.yaml --library LIBRARY --playlist CREATE/after --slot ORIGINAL --return-trial SELECT --live-history EDIT --live-history RESTORE
```

The return requires its own approval as in [recall and return](#recall-and-return). A retained edit marker is allowed only when journal replay and a fresh check establish full restoration. An interrupted exercise may be verified only through its observed steps. If a verified movement still needs reversal, only a new restoration review is available. A missing or contradictory observation blocks advancement.

For the stopped SP2016 Reverb pre-delay exercise only, an offline verifier can establish that the sole delivered probe changed the scalar, position, dormant subdivision and display. It requires the original intent and review, all four notification values, the exact snapshot and repeat, complete `after` and independent `recheck` reads, every saved file and the original clean selection. A conflicting observation or an additional delivery blocks this path. The result reports `exercise_verified: false` and `working_restored: false`. It cannot resume an edit or save the change. The only permitted operation is a separately reviewed return to the original slot with `--discard-interrupted-pre-delay` and a fresh matching inventory. Ordinary returns cannot use this flag.

For a stopped unsynced timing exercise that moved out and back, keep both original notifications and snapshots, the forward repeat, the delivery claim and both complete reads in `STOPPED/after` and `STOPPED/recheck`. This check applies only to a withdrawn timing trial with an exactly confirmed forward display change, as observed on Bouquet Delay LFO Rate, Stutter Reverb Decay and Instant Phaser LFO Rate. The requested forward movement must match exactly. On reversal the normalized position, display, subdivision and all unrelated working data must be unchanged from the start. Only the next lower 32-bit floating-point scalar qualifies. All 99 saved programs must match.

```text
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify STOPPED
rigzen h90-select pair.yaml --library LIBRARY --playlist SELECT/before --slot ORIGINAL --return-trial SELECT --live-history STOPPED
```

For this discard only, a prior position exercise whose final receipt is missing can count as a completed reversal. Rigzen must verify the original claim, both notifications and snapshots, a byte-identical forward repeat and a separate full read matching the exact reversal. The reconstructed exercise cannot unlock a point for editing.

Include any earlier complete revisions in order with `--history` for inspection and `--live-history` for the return. Keep the selection, revisions and new return journal beside their original attempt claims. Only after reviewing the discard, repeat the second command with `--execute --selection-id ID --muted --confirm-pc-map --discard-interrupted-position --out RETURN`. This sends one Program Change after two matching fresh checks. It must recall the exact original clean state. The stopped exercise remains unverified with `working_restored: false`. It cannot authorize a save, retry, further edit or new audition. Use `--verify RETURN` on the preview command to check the return offline.

If the last playlist read failed after all control notifications, snapshots and required repeats were recorded, keep the journal intact. Only if both `EDIT/after` and `EDIT/result.json` are absent, the same pedal is still selected and no one else has edited it, collect the missing read with `rigzen read h90 --playlist --target --out EDIT/after`. Then run `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify EDIT` offline. Check the observed step count, restoration result and saved files. Do not resend the edits or replace an existing observation.

If a forward exercise stops after its notification and snapshot but before the unchanged repeat, keep the original snapshot and delivery marker. Collect the missing `EDIT/after` and a separate `EDIT/recheck` with the same full read command. Neither may replace an existing observation. For an ordinary exercise both full snapshots must reproduce the retained snapshot exactly. Verify offline and check `rechecked_probe` before proposing a separate restoration. An interrupted exercise cannot resume or supply a save.

### Check the active mode

Read `activation` before describing what a change will do. The controlling menu, its current label and `any_of` describe the operating mode. An unknown or inactive mode leaves the audible result open. Some verified settings can still store a value independently of that mode. Change a controlling menu separately and refresh the working controls before adjusting a dependent amount.

Use `allowed_values` when present, including the two endpoints on the tested Sculpt Filter Post control. Ordinary changes must use one of the listed values. A read-only control with `exercise_only` accepts just that exact probe for a reversible test. For instance, the Manual control on an Instant Phaser with an oscillator source cannot be offered as a normal adjustment.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --exercise --changes "$PROBES"
```

Set `PROBES` to a JSON array of reviewed changes. With MCP, pass the same array as `changes` and set `exercise` to true on `h90_preview`. An exercise and an accepted edit have separate approvals.

#### Switch MicroPitch Shape

On the tested MicroPitch layout, start with LFO and an independently editable Mod Rate. The only supported transition is between LFO and −ENV. Change Shape separately from the rate. In −ENV the H90 renames Mod Rate to Mod Sens. The verifier requires both name fields, the exact selector value and unchanged rate, position, display, mappings and other controls. Refresh the controls before requesting another edit. Restore LFO before saving. The +ENV setting and adjustment of Mod Sens remain unavailable.

#### Exercise Stutter Trigger Mode

On a matching Stutter selection, look for a separate `exercise_only` proposal for Trigger Mode. The effect, selector, Chance and Env Sens must have the expected saved and working fields without linked properties or assignments. Review the single proposed change by itself with `--exercise --changes`. Its readback, unchanged repeat and exact return must all pass. The exercise for all knobs excludes this selector.

Include the completed exercise in the history of the same selection. A subsequent separate revision may then switch between Chance and Envelope. Check the active mode again before changing a dependent amount. Manual and saving this selector remain unavailable. For a full return, Rigzen restores and verifies adjusted amounts before returning the selector.

### Exercise one numeric control

The profile can offer a single `exercise_only` change for Hall Decay and for selected feedback controls. Review that exact object under `read_only_controls` and pass it as the only element of `--changes` with `--exercise`. Use a clean selection, isolated monitoring and the [normal exercise procedure](#exercise-and-restore-controls). Automatic knob exercises and combined save trials skip these controls.

For feedback, the proposal reduces a nonnegative setting or moves one step above zero. It excludes high regeneration settings above three quarters of the lesser of the upper bound and 100. For Hall Decay, the original numeric display must preserve the exact seconds, and the proposed point is the next lower whole second above zero. A fractional feedback display requires an exactly reversible starting position. Review the return method in the second step.

Include the complete exercise journal in this selection’s history. Only the original and tested numbers in `allowed_values` can then be used in a standalone change. The limits on the widget identify the control. They do not grant additional values. A save needs its own independent projection and approval. An interrupted exercise or a different selection grants no working edit.

### Measure a legacy display knob

Some legacy knobs show a blend, note or other label with no verified text input. Look in `read_only_controls` for a `position_trial`. The knob stays read-only for ordinary changes until the trial passes. Only the specific proposed position can be tested. These tests can make large changes. Start at the original working sound with monitoring isolated.

Rigzen checks the original value and position for a reversible conversion and the proposed position against the recorded increment. It excludes mapped targets, saved expression endpoints, other companion fields and protected selectors. The pedal must confirm the result.

The profile includes single-control grid trials for Diatonic Key and Scale, HarPeggiator Sequence A/B, Rhythm A/B and Effects A/B, Mod Delay Mod Shape, Quadravox Key and Mode, and Synthonizer Shape A. Each requires an exact saved scalar, a matching unassigned working knob, the declared saved layout and the effect tempo mode off in both the file and the working read. Diatonic and HarPeggiator also require the sync flag in the algorithm payload to be set. Only those specific non-timing fields qualify on such a layout. The widget bounds and grid identify a candidate. They grant no choice labels, editable range or save permission.

Two object controls can also offer a standalone grid trial on side A. Quadravox+ Division and PolySynth Play Style must each start at the exact saved and working zero position and value. Rigzen checks the full object layout, ordered labels and linked fields, including the other knobs on that effect. The trial requests one recorded step for Division or position 0.75 for Play Style. Neither proposal predicts the resulting number or display. Keep the journal even if the trial stops. A new setting requires `object_grid_trial.accepted` to be true and verification to confirm the return. The resulting pair is working-only.

For these trials, look for `standalone_trial: true` and a `position_trial` on the same row. `position_trial_blocker: off_grid_start` means the starting position falls between recorded steps. `position_resolution_mismatch` means the pedal reports a different increment. Leave the control alone in either case. Never round the starting point or try to enter a nearby label.

Start with one trial. Set `TRIALS` to a JSON array containing the exact `position_trial` object for that control and use the same array for preview and execution.

```sh
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --exercise-positions --changes "$TRIALS"
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --exercise-positions --changes "$TRIALS" --execute --approve EDIT_ID --muted --out TEST
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify TEST
rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --history TEST
```

In MCP use `h90_preview` with `exercise_positions: true` and the same `changes` array. Omitting the array in either interface selects the trials eligible for a batch. For a standalone trial, pass only that control’s listed proposal. A replay-only position is unavailable for new trials. The `value` in a trial is the proposed position. Rigzen reads the resulting scalar and label from the pedal. It checks all three fields in the notification and independent observation, reads again without another edit, then requires an exact return before testing the next knob.

After a complete exercise, keep its journal in the history of this selection. For `mode: measured_position`, choose one of the two `measured_points` by its display and pass its numeric `value` to an ordinary change. These are the only allowed settings until an additional trial passes. Each readback must match the recorded value, position and display. Check `save_probe` and the complete save projection separately. A tone file alone cannot authorize a measured point after a new recall. An interrupted exercise unlocks no controls.

For a grid trial, the private inventory keeps `position_trial` and `standalone_trial` as flags while the control is read-only. Include the verified journal in this selection’s exercise history when rebuilding the inventory. The two measured values then have limited working support and a verified return. Saving remains blocked. Keep the original selection and all 99 saved files unchanged. A separate recall starts a new qualification.

After a verified return, some independent 0–100 widgets offer one `additional_position_trial` in `controls`. To test it, use that object alone in the changes array, keeping the first exercise in history. Automatic tests skip this proposal. A fresh notification, readback, repeat and complete reversal must confirm a distinct point. Keep both journals in order. Use the exact numeric `value` from `additional_measured_point` for working edits. This extra value cannot be saved. The original `measured_points`, display choices and `save_probe_value` still refer to the first pair. No intermediate value is inferred.

If the [qualified profile](device-profiles.md#qualify-a-specific-operation) also lists `display_choices` on that control, the exact string from that list is a valid `value` in `--changes` and in an ordinary MCP `h90_preview` change. Rigzen looks up the corresponding measured number before generating the preview. It never parses, rounds or interpolates display text. Use numeric values in exercises, revision documents and saved tone definitions. A different selection or a missing measurement removes the display choices.

On the tested TremoloVerb, Stereo Depth at position 1 has raw value 200 and displays 99. The tested position 0.25 has raw value 50 and displays 50 under the name Mono Depth. Use the original control name in the request. Rigzen checks both names, the raw value, the position and the full display text against the working observation and notification. Intermediate positions remain unavailable.

If the last forward notification and a complete `TEST/after` survive but the repeat read is missing, a second full read can confirm the movement. With the same precautions, use `rigzen read h90 --playlist --target --out TEST/recheck` and verify the journal offline. Look for `rechecked_probe`. Both full reads must agree with each other, the original notification and any recorded snapshot. The session then allows only a separate restoration plan. Never remove or replace conflicting evidence.

If a position trial stopped after retaining the original notification, snapshot and repeat, keep all three and the original delivery marker. An independent `TEST/recheck` alongside the original `TEST/after` must agree with the last confirmed position. Look for `rechecked_position_probe` in the offline verification and review only the restoration. A new complete exercise after restoration is required to establish the point for editing.

A very small time change can move the scalar and position without changing the display. In a PolyFlex trial the pedal reported a 1 ms change while both values displayed as `0.00 s`. Rigzen stopped at the first movement. Two matching full reads and the retained repeat confirmed the exact proposed position and the unchanged label and subdivision. A separately approved reversal restored the working sound. The original selection and all 99 saved files matched on return. This trial earns no editable or saveable point. Both this AE Hold Time proposal and the earlier Bouquet Delay LFO Rate proposal are now available only for replay.

If that separate one-step restoration stops without a receipt, keep its original notification, snapshot and complete `RESTORE/after`. A matching independent read in `RESTORE/recheck` allows offline verification with `--history TEST --verify RESTORE`. Check `rechecked_position_restore` and `verification.working_restored`. Only an exact return to the original working state qualifies. A reconstructed receipt never authorizes a new setting.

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

Replaying the independent working observations offline separates the 20 unresolved readings into four groups.

| Comparison reason | What the observations establish |
| --- | --- |
| `synced_scalar_with_matching_subdivision` | Ten Glitch and GrainMod times or rates had active tempo sync and the same nonzero subdivision. Their numeric values still differed. |
| `scalar_with_matching_position` | GrainMod Direction Mod differed by one single-precision step with the same position. |
| `position_difference` | Instant Phaser and Instant Flanger Env Release, plus Head Space Feedback and Tape Hiss, had equal numeric values and different positions. |
| `no_saved_knob` | The three VocalShift Solo controls, TriceraChorus Env Mix and Looper Play Speed had working values without a verified saved counterpart. |

All 20 remain outside live editing. Comparing the saved keys in the larger example library helps explain why.

- None of eight VocalShift examples stores a separate Solo object. All eight TriceraChorus examples contain an envelope value and a pre-taper field without a verified Env Mix key. The three Looper examples have Record Speed without a distinct Play Speed field.
- Rounding the two working Env Release positions to six decimal places reproduces the saved single-precision positions. This does not work for Head Space. Its examples store three different Feedback positions for one value and two Tape Hiss positions for another. There is no confirmed rounding rule.
- Glitch Reverb Decay and GrainMod Direction Mod Rate each have examples with two different scalars for the same subdivision. A matching division or an adjacent floating-point value cannot establish an exact reversal.

The comparison also matched 1,475 properties and 456 controller targets. The general performance reader reported 327 unresolved entries, including assignment interpretations. The audit keeps them separate from the raw record checks. No listening test was performed.

For the tested Sculpt Filter Post control, `allowed_values` lists the only two eligible values. A request for 99 displayed 99 but the observed scalar was about 99.05. The exercise stopped. Replaying the matching notification and two independent readbacks permitted only a separately reviewed restoration. The incorrect value did not count as a successful adjustment or a matching repeat. The factory default and the original endpoint subsequently passed an exact reversal.

### Offline working previews

On separate archived recalls of these 38 programs, the CLI and MCP listed all 911 effect knobs exactly once. Both produced identical previews for the 384 eligible knobs and zero edits on an unchanged request. A separate exercise preview planned a change and a reversal for each. The other 527 knobs stayed read-only.

| Working controls on those examples | Count |
| --- | ---: |
| Direct numeric entry | 166 |
| Whole-number display entry | 160 |
| Integer menu selection | 58 |
| Unverified numeric or display domain | 224 |
| Assigned to a controller | 217 |
| Unverified menu | 30 |
| Linked time or rate, or active tempo sync | 28 |
| Unsupported widget or metadata | 8 |
| Difference or missing saved field | 20 |

These counts depend on the selected examples. They exclude gain and bypass. A successful preview establishes the plan only. Actual control changes and successful reversals require separate device evidence.

### Complete sweep of eligible knobs

On Windows with H90 firmware 1.13.3.91, a new sweep tested **all 384 eligible knobs** on the same 38 pairs. The 166 direct numeric controls, 160 whole-number display controls and 58 menus covered 72 algorithms. The other three algorithms in this collection were Mute, which has no effect knobs, and Filter Pong and Tape Echo, which needed different examples in the earlier representative tests.

For each accepted change, an independent read confirmed the repeat without another write. Each reversal had to recover the original working settings exactly. Replaying all 38 returns confirmed that the original working program matched and all 99 saved files stayed unchanged. The sweep sent no looper transport actions.

Seven journals stopped. Position-based reversals of Hall Low Level, SpaceTime Delay B, Sculpt Mix and Room Mix needed individually reviewed corrections. The Sculpt Filter Post request for 99 failed as described above. Its endpoint test passed separately. One missing final read and one interrupted Auto EQ read needed independent observations before verification. Auto EQ then required a separate restoration. None of the interrupted requests were resent. These results cover the observed examples and tested values. They do not establish full ranges, persistence, listening quality or physical controller response.

### Expanded offline coverage

Replaying the same 38 clean selections and their original edit journals preserved every selection ID and the 384 earlier controls. The CLI previewed another 28 controls across 18 pairs, including VocalTune compressor times, VocalShift latency, PolySynth LFO destination, Glitch Flux, Quadravox Delay D and VocalShiftMIDI Bend Range.

| Working controls at the 412-knob milestone | Count |
| --- | ---: |
| Direct numeric entry | 168 |
| Whole-number display entry | 177 |
| Integer menu selection | 67 |
| Unverified numeric or display domain | 205 |
| Assigned to a controller | 217 |
| Unverified menu | 21 |
| Linked time or rate, or active tempo sync | 28 |
| Unsupported widget or metadata | 8 |
| Difference or missing saved field | 20 |

The 412 eligible controls each had a forward and reverse preview. Repeating the original settings on every pair produced zero edit steps and zero net changes in the save projection. The other 499 stayed read-only. An offline native round trip succeeded for 286 of the 412 proposed values on the pinned examples. The remaining 126 lacked an independently editable saved field on that example. These are offline checks only.

### Additional connected controls

All 28 additional knobs passed a change and reversal on the 18 affected pairs. Twenty-seven had zero-write repeat checks. The first Glitch Type read was interrupted. Two independent reads and the notification matched the requested value. A separate reversal restored the original working data. The other two Glitch settings ran in a new exercise. Each return verified all 99 saved files and the original working program. These tests cover the measured changes on this firmware.

During a separate hardware pilot, the first SP2016 Reverb Pre Delay change also moved an inactive subdivision. Rigzen stopped after that single edit. Independent reads and the original notification confirmed the four changed properties and no other working control differences. A separately approved return discarded the probe. All 99 saved files and the original working snapshot matched afterward. This pilot did not verify an adjustment and reversal. Linked times and rates stay locked.

### Control eligibility on a fresh selection

Replaying 38 archived selections on 1.13.3.91, the CLI and MCP returned the same 911 knobs. Of those, **426** were available for ordinary edits on the starting examples. These comprise 170 direct numeric controls, 177 display entries and 79 menu choices, including two controls limited to a pair of values each. Seven writable amounts were inactive and one had an unresolved mode. A change to a stored value cannot establish an audible result.

Of the other 485 readings, 217 had assignments, 28 involved linked times, rates or tempo sync, 20 had differences or missing saved values, and eight had unsupported metadata or widgets. Another 201 lacked verified numeric domains and eight lacked verified menu domains. Three required separate exercises. Fourteen of the 201 had a proposed position test. A proposal alone leaves a control read-only.

These are starting conditions on particular examples. A verified trial can reveal a narrower edit in the current selection. A new selection needs its own evidence. Use the [inventory](inventory.md) to distinguish available edits, actual reversals and native save probes.

### Reversals and measured settings

Exercises on 20 of those programs on firmware 1.13.3.91 covered 31 knobs. Fourteen were ordinary edits, including the restricted MicroPitch menu. Fourteen legacy position trials established two usable points per knob. The separate Stutter Trigger Mode exercise enabled its two tested modes. Two Manual controls on oscillator-driven effects passed their exercises and remain unavailable for ordinary edits in that mode. Each return checked the starting working program and all 99 saved files. There were no saves in this sweep.

Together with the earlier trials these histories establish reversals for **443 of 911** knob readings. They expose **441** for editing on the verified selections. Of these, 424 use their listed domains and 17 have just two supported values. Starting again without the history leaves 426 immediately available. The extra 15 require successful exercises on that selection. A verified value change leaves the audible effect untested.

The MicroPitch trial stopped before the repeat. Two complete reads reproduced the retained snapshot, including both changes from Mod Rate to Mod Sens. A separate review restored Shape and both labels. The depth trial on TremoloVerb stopped on a change from Stereo Depth to Mono Depth. After checking the original repeat and two full reads, a separate reversal restored the exact original. A new complete exercise confirmed both points. Neither stopped trial unlocked a position. The [inventory](inventory.md) keeps the reversal method with each control.

### Additional verified timing and menu controls

A later pass on the same 38 examples brought the total to **470 editable readings out of 911**, each with a verified adjustment and reversal. Of these, 40 offer only two measured points on that selection. Two additional controls have reversal evidence but stay inactive. Replay exposed no change to any saved program. The connected tests returned to the original working snapshot. This pass made no saves or listening comparisons.

At that stage the inventory marked 427 of these 470 readings as supported and 43 as partial. The partial group includes the 40 measured pairs and three other restricted controls. Inspect the permitted values before proposing a revision. The remaining 441 of 911 readings stay read-only, including 217 assigned to controllers.

At this stage, four timing trials still lacked confirmed edit permission on these examples. A selection notification was incomplete before either Quadravox+ trial. Stutter Length and PolySynth Attack returned to their original settings, but incomplete reads prevented a full receipt. The retained observations allowed a safe return without introducing an editable value.

Three separate timing probes returned the same normalized position and display but a raw value one floating-point step lower. A fourth moved below the displayed precision. All four are withdrawn from new trials. The [recovery checks](#exercise-and-restore-controls) preserve those discrepancies.

### Feedback, decay and additional points

On firmware 1.13.3.91, 16 sessions completed 48 reversible exercises. Each checked the requested working change, a repeat with no further edit, restoration and all 99 saved programs. A stopped exercise contributed no new values. After independent observations, a separate verified restoration and a clean return, fresh sessions completed the affected exercises.

Comparing all 911 knob readings on the same 38 programs retained every previous edit and added Hall Decay, 17 feedback readings and Room Reflection. All **489 editable readings** have reversal evidence. The inventory lists 427 with their supported domains and 62 with restricted choices. Among the latter, 35 measured position controls offer two points and six offer three. Other limited controls include selectors and the newly exercised numeric choices. Of the 422 unavailable readings, 217 are assigned to controllers and 156 still lack a verified numeric domain.

The six extra working values cover Octaver Oct-Fuzz Mix, Filter Pong and Mod Delay Delay Mix, Synthonizer Vox Mix, and Crystals and H910 H949 Pitch Mix. These values require the original pair and the additional exercise in the same selection. They do not extend the [save projection](h90-live-save.md#expanded-offline-save-checks).

### Additional working menu points

On Windows with firmware 1.13.3.91, eleven more readings passed an
isolated change, unchanged repeat and exact reversal. The trials covered
Synthonizer Shape A, Mod Delay Mod Shape, Quadravox Mode, Diatonic Key
and Scale, HarPeggiator Sequence A and B, Rhythm A and Effects A and B,
and Quadravox+ Division. Each returned to the starting program with the
same working snapshot and all 99 saved programs unchanged. Only the
measured pair of values is available for each control. These tests
authorize no interpolation or native save.

PolySynth Play Style returned a percentage between menu labels. Its
working value changed and returned exactly, but its display did not
match a declared choice. The history remains usable for verifying the
return. The control stays read-only. Replaying this reversal with the matching
earlier selection removes the proposal from that inventory while retaining
the other measured points.

The new replay retained every earlier editable reading and its measured
values. It found 500 editable readings out of 911 on the 38 programs.
All 500 had a verified reversal. Of 52 measured position controls, 46
offer two points and six offer three.

Fresh checks on Quadravox+ Pitch Mix and Delay, Stutter Length and
PolySynth Attack brought the total to **504 editable readings out of 911**.
All four verified the outward edit, zero-write repeat, exact reversal and
unchanged 99 saved programs. The three sessions also rechecked seven existing
controls and returned to the original clean selection. Of 56 measured position
controls, 50 offer two points and six offer three. The remaining 407 readings
include 217 with assignments and 144 with unverified domains. Blackhole Gravity
still lacks a confirmed domain. The starting positions for HarPeggiator
Rhythm B and Quadravox Key were off the reviewed grid.

### Working control results

On Windows with firmware 1.13.3.91, 39 recall and return trials covered all 75 algorithms. The first 38 programs used the series and parallel collection above. An additional Filter Pong and Tape Echo pair used unassigned knobs that were unavailable in the original examples. This pair was imported once to an inactive INIT position. All 98 other programs and the working program stayed unchanged during creation. The B-side Tape Echo variant qualified for live control only after its product, version, ten saved values and ten working addresses, keys and objects matched.

| Operation | Verified coverage |
| --- | --- |
| Effect-specific setting | A knob on each of the 74 algorithms with knobs. Mute used gain and bypass. |
| Gain | 74 algorithms. The HotSawz example had both gains assigned. |
| Bypass | 74 algorithms. Looper used Filter and input gain. No looper transport actions were sent. |
| Unchanged repeats | 222 requests covering 224 control settings. Two paired MCP repeats rechecked both gains without sending changes. |
| Restoration | All 39 trials returned to the starting program. Every trial preserved the 99 saved program files present at the start of that trial. |

Six journals stopped during testing. One bypass change needed a separately verified reversal. Two interrupted reversals were resolved from their original notifications and independent reads. DynaVerb Low Level, HotSawz Attack and H910 H949 Mix needed separate numeric corrections after position entry introduced a small difference. The planner now selects numeric restoration for these cases. Each return required the complete original working settings, including the exact scalar and position.

An independent session read two external gain changes, blocked an overwrite and allowed an unrelated knob preview. A second read after restoration cleared the protections. This trial used another Rigzen session to make the changes. Physical controller behavior and listening remain untested.

The tests establish representative working edits on each algorithm. They do not establish every value, assignment or side combination. The library save and recall checks concern separately created programs. The live editor makes no persistent writes.
