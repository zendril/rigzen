# Keep an accepted H90 working edit

Use `h90-live-save` after [refining a recalled program](h90-native.md#refine-a-recalled-sound). It creates one new program at an inactive INIT position. It leaves the original save and the marked working edit in place. Recalling the new program and returning to the starting selection each need a separate review.

Keep the definition, library and journals private. Use the same pedal, library, verified outward selection and ordered live history throughout. Replace `N` with an independently confirmed free position from 1 through 99 and choose a new, unused name. An INIT title alone cannot establish availability. Check reservations and external MIDI dependencies before approving any position.

## Check which adjustments can be kept

Run `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT` or call `h90_controls` before editing. Include any existing `--history` folders in order. Each editable row includes a `save_probe` for the listed probe value on that particular recalled example.

| Result | Interpretation |
| --- | --- |
| `native_roundtrip` | The library writer encoded this probe and reversing the change reproduced the original saved program in full. |
| `no_native_field` | The working knob lacks an independently writable saved field on this example. |
| `native_check_failed` | The writer could not reproduce this exact proposal and its reversal. |
| `no_probe` | There was no eligible test value. |

Use the live control name in requests even when the corresponding `draft_control` label differs. The `save_coverage` totals distinguish effect knobs from gain and bypass settings. They describe independent probes against the starting program. A passing probe establishes one value, without testing the pedal or confirming other values.

The controls report includes `save_projection.status` for the current sound. Preview adjustments with `--changes`, `--revision`, `--audition` or `h90_preview` to see the same check for the complete set of edits that would remain afterward, including earlier changes.

| Status | Next step |
| --- | --- |
| `native_roundtrip` | The combined draft passed the offline checks. Audition and verify it before saving. |
| `working_only` | Restore the listed `blocked_changes` or revise the combination if `combination_only` is true. |
| `manual_change` | Restore the protected controls by hand and refresh. |
| `restoration_required` | Review a separate restoration. Tone export is suspended until it succeeds. |
| `unchanged` | There are no net edits to keep. |

Check `save_projection.recall_checks` even when the draft round-trips. A `position_rounding` warning shows the requested Flanger Speed Mod value, its normalized position and the value obtained by converting that position back on the 0–99 scale in single precision. An `unstored_subdivision` warning identifies a linked timing control with sync off and no matching saved subdivision. Verify the full working data after selection in both cases. Neither warning predicts the firmware's behavior or changes the requested value.

New saves reject Flanger Speed Mod entries that lose precision on that scale. Only 55 has the specific repeated failure recorded below. Review `alternative_requests` and audition a new value before a new save. For Speed Mod on B at 55, `prior_exact_example_request` distinguishes the observed 54 example from nearby values that only passed the numerical check. Rigzen never substitutes it automatically. When VocalShift Delay C lacks a stored subdivision, `known_intermittent_recall` identifies the affected control and `save_coverage.trial_restriction` explains why Rigzen omits the combined trial. An explicit edit can still be reviewed and saved. Compare the complete recall including the inactive subdivision.

When `new_save_blocked` is true, the writer may still report an exact offline round trip. For one isolated recall risk, `reviewed_revisions` can show complete alternatives that passed working and native checks against the original pinned sound. `leave_original` omits the affected change. `prior_exact_example` uses a value that recalled exactly in a separate trial. Both preserve the other overrides. An empty settings list means keeping the original sound. Review the entire list and audition any revision separately. Nothing is applied automatically.

A control can have a successful offline probe and a separate `save_restriction`. For MicroPitch Shape, the alternate label on the rate control prevents binding the same controls after a fresh selection. The projection stays `working_only` until Shape returns to LFO. The automatic test skips that selector and any Flanger probe with a rounding warning. Check `save_coverage.omitted_from_trial` for these exceptions.

Some controls require a standalone edit after a successful exercise in the current selection. For Pump Control, Auto Engage and Retrig Src, use the offered selector exercise. For the measured times on Wormhole and SP2016 Reverb, use the offered position trial with tempo sync off. The original and edited points must keep the same dormant zero subdivision. After a complete reversal, preview just the one change and check its projection. A fresh selection needs fresh evidence. The combined trial omits these controls.

The same standalone rule applies to the measured Compressor on Sculpt, Treble and Compressor on EQ Compressor, Sustain on CrushStation, Toe A and Toe B on PitchFlex, Head 1–4 Div on Head Space and the unsynced Instant Flanger LFO Rate. Each requires a complete position exercise on the current selection, including the repeat and exact return. Use the offered point only. Restore all other changes before saving. A missing or changed stored timing subdivision blocks the save.

Eleven [measured menu points](h90-native.md#additional-working-menu-points) can also use a standalone save review after a complete position exercise. Both measurements must match the declared widget and the exact proposed movement. Quadravox+ Division requires the saved scalar and position together. The ten legacy fields require independent decimal tokens with no linked values. These controls accept only the exercised point or its original setting on this selection. A fresh selection needs its own exercise.

Five other measured controls can preserve a nonzero subdivision with sync off. The profile specifies the exact stored code for each control. The reference, both working measurements, the saved object and the new recall must all retain that code. Use the normal single-control exercise and save review. The subdivision itself cannot be changed by this operation.

| Algorithm | Measured control | Stored subdivision |
| --- | --- | --- |
| PolySynth | Freeze Rel | 20 |
| PolySynth | LFO Rate | 18 |
| PolyFlex | Flex Time, Return Time | 18 |
| Sticky Tape | Flange Length | 6 |

A different code on a different example needs its own evidence. These checks do not establish physical recall of a changed timing value.

The private saved definition retains the exact `measured` scalar and includes `position` only for fields that store both. Keep both fields unchanged. Reopening that definition can compare the saved file for recall. It cannot authorize another import or supply exercise evidence. The original working display and position must still match on recall, including on effects that store only the scalar.

Stutter Trigger Mode requires a separate working revision. Its `dependent_amounts` restriction allows unrelated changes in the same saved program if Chance and Env Sens both stay at their original values.

### Inspect a saved taper field

The following knobs have two saved numbers on the checked examples. A working edit confirms the knob value and display. It leaves the second saved number, the taper companion, untested.

| Algorithm | Side | Working controls |
| --- | --- | --- |
| HotSawz | A | Attack |
| Harmadillo | B | X-Over, Drive |
| Reverse Reverb | B | Mix, Late Dry, Diffusion, Low Level, High Level, Contour, Mod Level |

Look for `save_restriction: unverified_taper` and `taper_requirement` in `h90-live` or `h90_controls`. Each row names both saved fields. `preserved_taper_test` checks a private copy with the old companion left intact. These knobs stay out of automatic save trials and normal saves. No matching saved scalar for any of the ten tested edits was found in the reviewed libraries and trial playlists.

Use the following **offline** comparison for a separately authorized reference experiment. It needs one completed, ordinary change immediately after the original library selection. Preserve the selection journal, the edit journal and its attempt record. Use the accepted live `sound.yaml` with exactly that change and confirm an identical audition requires zero edits. An exercise that reversed the change cannot supply the marked audition.

The reference must already exist on the same pedal. A player would need separate approval to use the pedal's own save function to store the exact audition with a fresh name in one verified inactive INIT, leave the original intact and return cleanly to the position used before `SELECT`. Reserve the destination independently and back up the playlist first. Capture a [complete target archive](install.md#target-reads) named `REFERENCE` after that return. If the destination, save or cleanup is uncertain, stop. The comparison performs none of those actions.

```sh
rigzen h90-live sound.yaml --library LIBRARY --selection SELECT --history EDIT --inspect-taper REFERENCE
```

The report requires one new identity set, 98 unchanged programs and matching device, playlist, effects, routing and assignments. It checks the two literal numeric fields on the registered layout. Replacing those tokens with their original spellings and restoring the original name and identities must reproduce the whole source. Any other changed field blocks the comparison. `pair` reports the observed scalar and companion separately. This establishes a difference between saved files. `save_operation_verified` stays false.

For an independent check, keep `reference_yaml` as a private selection reference for the existing file. Use [ordinary library recall](h90-native.md#recall-and-return) with `REFERENCE` as the playlist, `REFERENCE/manifest.json` as the library and the reported slot. Selection and return require their own reviews. Supply the outward journal as `OUTWARD`.

```sh
rigzen h90-live sound.yaml --library LIBRARY --selection SELECT --history EDIT --inspect-taper REFERENCE --taper-recall OUTWARD
```

`reference_recall_verified` requires matching selection notifications, an independent clean read, all 99 saved positions unchanged during selection and the exact working audition including positions and displays. Keep any `recall_differences`. A single matched point cannot establish a conversion, authorize a write or verify a Rigzen import. Retain all evidence privately for a profile review. These inspection checks have synthetic test coverage. A physical reference trial is still needed.

### Prepare a repeatable save trial

Immediately after recall, `save_coverage.test_revision` can supply a combined trial for eligible knobs. Check `save_coverage.test_sides` for each effect's contribution. A side without a qualifying knob may receive a small input gain reduction. With `no_automatic_change`, that side is absent from the trial. Review its editable controls individually. Automatic proposals never change bypass. A null proposal means no combined trial was prepared. Inspect every suggested change and isolate monitoring before any physical test.

Preview the proposal with `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --save-trial` or call `h90_preview` with `{"save_trial":true}`. To test a subset instead, provide its changes directly. Use [the ordinary edit review](h90-native.md#refine-a-recalled-sound) to audition the trial. After independent verification, keep the accepted definition as below or review a [full restoration](h90-native.md#exercise-and-restore-controls). Repeat with a separate selection for each program. The proposal grants no edit, save or recall permission.

## Check the accepted sound offline

Store the `tone.yaml` field from `h90-live` or `h90_controls` in your private definition. Use one `--history` per revision or refresh in order. For an attached MCP session these are the numbered revision folders. The examples use one revision named `EDIT`.

```sh
rigzen h90-live sound.yaml --library LIBRARY --selection SELECT --history EDIT --audition
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --simulate
```

The audition must show zero edits. Simulation checks the exact live definition against the last verified working observation. It compiles a pinned library draft, checks the changed values at their saved addresses and reverses those fields and the new name on a private copy. The original file must then match in full. The simulated import uses a separate in-memory playlist and sends nothing.

In a live MCP session, call `h90_save_preview` with `tone_yaml`, `name` and `slot` for the same rehearsal. This cancels any pending edit approval. MCP cannot stage, save or select a program.

A save requires a completed revision, at least one net change and the expected marker. Each changed control must be supported by both the working editor and the pinned library writer. A working adjustment can be unavailable for saving. Restore or revise unsupported changes and review the new definition. Return protected manual controls to their exact approved values by hand and refresh before saving. An unresolved exercise first requires its own reviewed restoration.

## Review one persistent save

Create a new private review folder. Check `working_slot`, `slot`, `name`, `aliases_before`, `live.changes` and `saved_tone`. Keep this folder unchanged. The approval covers a single import to that position.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW
```

Only `--execute` opens the H90 on Windows. Close other clients, isolate monitoring and keep the pedal idle. Confirm the exact inactive INIT and use this review's `save_id`.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --execute --approve SAVE_ID --muted --confirm-init --out SAVE
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --verify SAVE
```

Rigzen checks the working edit and all 99 programs twice before sending, with a durable attempt record between the reads. It verifies the slot notification and a separate full read, including the newly saved file, the 98 other programs and the original marked working bytes. The save receipt has `recall_verified: false`.

## Recall the verified save

First review the selection offline. Confirm that only the isolated H90 receives channel 1 and that PC 0 selects position 1 with a linear map. Leaving the marked working program replaces that working state. Use `--leave-saved-edit` only after checking the save and confirming no other edits are pending. The new `selection_id` covers one Program Change.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --execute --approve SELECTION_ID --muted --leave-saved-edit --confirm-pc-map --out RECALLED
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --verify RECALLED
```

The recall review requires the original import journal and the exact post-save state. Rigzen checks both notifications, a separate clean read of the new identity, the name, effect labels, routing, assignments, control values, positions and displays against the audition, and preservation of all 99 saved programs. The changed controls must also agree with their new saved fields. Look for `recall_verified: true` and `auditioned_controls_match: true`. Listening remains a separate check.

## Return to the original selection

After successful recall, review the return to the position that was selected **before** `SELECT`. Keep that position distinct from the edited source and the new save. Check the returned slot and use the new `selection_id`.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --execute --approve RETURN_ID --muted --confirm-clean --confirm-pc-map --out HOME
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --verify HOME
```

After the reviews, keep `saved_tone.yaml` from the save result as the library definition for the new program. This is a pinned draft with the new title and accepted settings. Use it with [ordinary library recall](h90-native.md#recall-and-return) from a compatible clean starting position. Keep the original inputs and evidence private for journal replay.

## Windows verification

On H90 firmware 1.13.3.91, a recalled Hall and Thru program accepted changes to the input gain and Hall Mod Level. Four further trials changed knobs on both effects.

| Effects | Routing | Adjustments |
| --- | --- | ---: |
| Wormhole and SP2016 Reverb | Series | 4 |
| Quadravox+ and Aggravate | Parallel | 4 |
| PolySynth and Undulator | Parallel | 4 |
| Sticky Tape and MicroPitch | Series | 12 |

For each of the five programs, auditioning the accepted YAML again required zero edits. A single save to a distinct inactive INIT slot preserved the working edits, the source program and all 97 other slots. A separate recall verified the adjustments, the new saved identity, working controls and controller records. A final selection restored the original working data. Only the new saved file changed. These trials establish the tested combinations only. They did not assess the sound.

### Expanded offline save checks

On 38 recalled examples from firmware 1.13.3.91, all 286 previously successful effect-knob probes still passed. The native writer also encoded and reversed 83 of the 126 earlier working controls that lacked a save path, plus 13 of 14 newly editable controls. That gives **382 of 426** ordinary edits with one successful probe on those examples. The other 44 still lacked an independent saved field. One of the 382 successful probes was MicroPitch Shape. Its label dependency still blocks saving the live edit. Session-specific measurements are counted separately.

A later profile check on the same 38 examples added 49 successful independent save probes. The 14 measured knobs and one restricted selector in those histories bring that set to **431 of 441**. The other ten controls have an extra saved taper field. A working-only preview may report a `preserved_taper_test` after testing a scalar change and preserving that field byte for byte on a copy. The additional value might override the change on the pedal. Rigzen excludes these cases from automatic proposals and ordinary saves.

After the [additional exercises](h90-native.md#additional-verified-timing-and-menu-controls), **455 of 470** editable knobs passed an offline save probe on the same 38 examples. This includes 11 more measured endpoints whose private definitions are bound to the exact pinned reference. Of the 15 remaining readings, ten have the extra taper field described above. Five have a nonzero inactive subdivision, covering PolySynth Freeze Rel and LFO Rate, PolyFlex Flex Time and Return Time, and Sticky Tape Flange Length. Those 15 readings were working-only in that check. The five timing controls now have the separate checks described above. The ten controls with an unverified taper field remain working-only. A saved pair for a different position or an unchanged value in another program cannot establish the correct companion for a new scalar. Rigzen still blocks a live save with the MicroPitch label change or a change to Flanger Speed Mod 55 even when the field itself can be encoded.

Replaying the [feedback and timing exercises](h90-native.md#feedback-decay-and-additional-points) brought the offline total to **479 of 489** editable knob readings on those examples. The ten extra taper fields remain unverified. Check `save_restriction` and `recall_check` even when the offline result is `native_roundtrip`. A saved timing value can decode correctly while the recalled knob position differs.

The [eleven additional menu readings](h90-native.md#additional-working-menu-points)
brought working coverage to 500 on those same examples. At that point 479
passed offline encoding. The other 21 comprised ten unverified tapers and
eleven measurements awaiting separate native field checks.

A later offline replay of those six affected examples verified the eleven menu probes individually. Each changed the intended native field and restored the complete original bytes. The ten unrelated taper controls remained blocked on the three other affected examples. These results establish no new pedal saves or recalls.

The probes verify one change and an exact return on a copy. The complete proposed revision has its own `save_projection`. Only a verified creation followed by a separate successful recall establishes persistence of that specific audition on the pedal.

The next three working sessions confirmed Pitch Mix and Delay on Quadravox+,
Length on Stutter and Attack on PolySynth. All 85 editable controls on those
three examples passed the offline encoding check. Pitch Mix preserves a
separate typed position. Delay preserves the original inactive subdivision.
Changing or dropping that subdivision blocks the measured edit. These checks
cover the measured points only.

Across all 38 examples, **494 of 504 editable readings** passed a native
encoding and readback probe. Ten controls still lack a verified relationship
between the working value and its saved taper fields. Keep those edits
working-only. Two previously observed differences on edited targets remain
blocked even though their native encoding passes.

### Broader live-save trials

Including the four two-effect programs above, 38 additional saves covered the other 74 algorithms. Each of the 37 remaining pairs used at least one change on each side. One pair had a second trial with a different definition. The tests changed 137 effect-specific knobs and 27 gain or bypass settings across those saves. An assigned control stayed protected even when that left only a gain reduction or bypass available for one effect.

The accepted YAML for each of the 38 saves requested zero further edits. Every new program occupied a separate verified INIT position. Save readback preserved each source and all 97 other positions. All 38 returns matched the original working program. The tests used no Looper transport actions.

- **36 of 38** matched the complete audition on the first recall. The other two passed the separate selection, identity and playlist checks. The strict comparison reported the following differences.
- **VocalShift and Bouquet Delay** matched all four requested changes. An inactive VocalShift Delay C subdivision differed with sync off. An independent selection from the saved YAML after a clean return matched all auditioned controls, including that subdivision.
- **Prism Shift and Flanger** recalled a Speed Mod value one single-precision step above the requested 55. The display and position matched. The difference persisted on an independent selection. A different trial changing Arp Order and Depth Mod while leaving Speed Mod alone passed exact recall.

These checks compare the accepted working controls with the returned program. The separate saved-knob report can still show inherited discrepancies on controls that were never edited. A later match does not replace a failed comparison. See [how to inspect a difference](#inspect-differences-after-a-recall).

### Follow-up recall tests

Two further creations used independent INIT positions. Both accepted definitions required zero edits when repeated. Each save preserved the original working edit and the other 98 programs. Each separate selection checked all saved programs again, followed by a return to the original clean program.

- **Prism Shift and Flanger** matched all eight adjustments with Speed Mod set explicitly to 54. The saved and recalled scalar was 54. Converting 55 to a single-precision position on the 0–99 scale and back gives the adjacent value observed on the earlier recall. The same calculation returns 54 exactly. This observation motivates the rounding warning. It does not establish which calculation the pedal used.
- **Glitch and H910 H949** matched 13 Glitch adjustments and the H910 H949 Mix setting. The first playlist read after import stopped on a checksum error. The original delivery marker, notification, candidate and a fresh full read verified the save without sending another import. The inventory records the reconstructed save verification separately. The later recall had its own notifications and full readback.

A third observation of each earlier save left its program bytes unchanged. The inactive Delay C subdivision read 1, 2 and 2 across the three selections. Its auditioned subdivision was 2. The 28 ms value, position and display matched every time. Speed Mod returned 55.000003814697266 on all three selections with its position and display unchanged.

Use `--compare-recall` on the recorded trial to inspect differences and recovery guidance. Rigzen blocks a new live save that changes Flanger Speed Mod to 55. To try 54, explicitly request the new value and review the revised tone. The original result stays in the inventory. The inactive VocalShift subdivision also remains a reported difference.

The [inventory](inventory.md) replayed 41 H90 working saves including the Hall trial. All 41 saved files passed verification. **39 of 41** first recalls matched the complete audition. Of 188 edited settings, 176 belonged to exact recalls. Another 11 matched in the two programs with differences. The remaining edited setting was Speed Mod at 55. Each entry describes one observed example. These results do not establish general recall for every knob or an audible difference.

### A recalled timing position differed

A separate PolySynth Freeze Rel exercise moved from 1,250 to 1,316 ms with sync off, repeated without another edit and reversed exactly. A new working edit to the same tested point required zero further changes. One creation in a verified INIT position preserved the working edit and all 98 other programs.

On first recall and a separate selection after returning home, the value and display were 1,316 ms. The inactive subdivision remained 20. Both selections reported position 0.374926894903183 instead of the auditioned 0.375. Both returns restored the original working program. The first recall stays failed. Audibility remains untested.

The firmware profile records the measured discrepancy in `recall_position_mismatches`. A new save at the same value and auditioned position is blocked. The live control stays available, and `recall_check` reports the different position. Rigzen never substitutes the recalled position for the one you requested. A `restore_request`, when available, identifies the original measured value for separate review on that working session. It grants no permission to edit or save. Earlier journals still verify offline. Use `--compare-recall` with both selections to inspect the repeated difference.

The inventory now covers **42 verified saves and 39 exact first recalls**. Among 189 changed settings, 176 belonged to full matches, 11 matched within programs with another discrepancy, and two differed. These counts refer to the tested examples only.

## If an operation stops

Keep all folders and adjacent attempt records together. Do not retry an uncertain operation, change programs or discard a marker. An initial preflight failure occurs before Rigzen records intent or sends an import. The two candidate files alone are preparation. Inspect the original journal and its sibling attempt record, then compare fresh full reads with the reviewed edit and playlist. If a claim exists or delivery is uncertain, never start another import from that review. Inspect the pedal before taking any further action. Use the matching offline `--verify` command. A missing final receipt can be recomputed from the complete original intent, notifications and independent archives. A contradictory receipt or missing notification blocks verification. A snapshot alone cannot verify a save. Offline replay establishes agreement of the recorded observations only.

### Inspect differences after a recall

If the new program was selected but its settings differed from the audition, keep the original journals. Do not repeat the save or recall. Inspect the failed comparison offline.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --verify RECALLED --inspect-differences
```

Inspection still requires the verified save, matching notifications, a clean independent read of the selected program and all 99 saved files unchanged during recall. Review every entry in `recall_differences`. The offline verification also shows `recall_comparison.properties` with pattern `single` and any matching `recovery` finding. This can isolate an unstored inactive subdivision, an adjacent scalar or a measured position discrepancy from the original journal alone. It cannot establish whether the difference will recur. Even when `edited_targets_match` is true, a difference elsewhere leaves both `recall_verified` and `auditioned_controls_match` false. Keep this result separate from a successful tone recall.

For a recognized difference, `recall_comparison.audition_projection` rechecks the recorded audition with the current save rules when the original library is available. Use the original pinned program as the starting point for any new audition. This report does not revise the saved evidence or authorize another attempt.

If the pedal remains on that exact clean selection and the differences are understood, review the return to the starting position. Check the destination and `library_save.recall_differences` in the preview. Use its new `selection_id` only for this return, with monitoring and MIDI still isolated.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --inspect-differences
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --inspect-differences --execute --approve RETURN_ID --muted --confirm-clean --confirm-pc-map --out HOME
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --return-from RECALLED --inspect-differences --verify HOME
```

A verified return reports `returned_home: true` and `returned_after_differences: true`. The recall comparison remains failed. The inspection flag cannot authorize a save or an outward recall.

In a Windows trial with VocalShift and Bouquet Delay, four edited controls agreed with the recalled program. An untouched Delay C had a different inactive subdivision. Both saved files held the same 28 ms value and neither stored a subdivision for this knob. The active value, control position and display matched. The inspection reported the difference, and a separately approved return restored the original working program. Only the new program changed on disk. The exact recall remained unverified.

### Compare the first failure with later selections

After a verified return, a separate [ordinary library recall](h90-native.md#recall-and-return) of the new `saved_tone.yaml` can supply another observation. Keep its entire outward `h90-select` journal and adjacent attempt record. Return home through that selection's own review. Never resend the original save or its marked departure.

Compare the observations offline. Repeat `--compare-recall` for each additional outward journal in order.

```sh
rigzen h90-live-save sound.yaml --library LIBRARY --selection SELECT --history EDIT --name "Evening" --slot N --stage REVIEW --recall SAVE --verify RECALLED --inspect-differences --compare-recall LATER
```

The comparison requires the same device profile, playlist, saved position, exact program bytes and pinned draft. Each transition must preserve all 99 saved positions. Other positions may differ between sessions. The report counts those separately. A snapshot alone is insufficient. Identical pairs of before and after observations cannot count twice. The archives cannot prove independent capture times or what caused a difference.

`recall_comparison.reads` starts with the failed recall. For each differing property, `observed` lists the exact values in that same order. The first recall remains failed even if every later selection matched.

| Pattern | What the supplied observations show |
| --- | --- |
| `repeated` | The same different value every time |
| `intermittent` | The first value differed and at least one later value matched |
| `variable` | Every value differed from the audition and they varied across reads |
| `later_only` | The first value matched and a later one differed |

For an untouched subdivision with tempo sync off, check the saved scalar, position and display separately. Leave the subdivision alone. A matching display also cannot establish that a scalar is exact. Even one adjacent floating-point step remains a difference.

When an edited scalar consistently differs, `alternate_audition` may offer a smaller set of changes that passed an offline native save check. Start a separate clean selection of the **original pinned program**. Leave the listed controls at their original settings and preview the remaining `settings` with `h90-live --changes`. An empty list means keeping the original sound. Listen before accepting any revision. Any new save and recall still need their own reviews and verification. The comparison writes nothing and never picks a nearby value.

### Restore an interrupted first edit

For a first ordinary change after recall with no final receipt, preserve the original review, delivery marker and every notification and observation. Only if the same pedal and selection remain isolated and untouched, collect a missing full `EDIT/after` read as described in [exercise and restore controls](h90-native.md#exercise-and-restore-controls). Collect one further independent read in a new folder with `rigzen read h90 --playlist --target --out EDIT/recheck`. Never replace existing evidence.

Run `rigzen h90-live pair.yaml --library LIBRARY --selection SELECT --verify EDIT` offline. The contiguous confirmed steps, both full reads, edit marker and all 99 saved entries must agree. The first full read can fill a missing final step snapshot only when that step's notification survived. Missing or conflicting evidence blocks recovery. Look for `rechecked_change`, `interrupted_after` and `restoration_required`. Use `--history EDIT --restore` to preview a separate return to the original working state. An interrupted batch cannot be resumed or saved, even if the confirmed steps covered the entire request.
