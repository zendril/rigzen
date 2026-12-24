# Roadmap

The [v0.1.0 prerelease](https://github.com/zendril/rigzen/releases/tag/v0.1.0) supports offline tone planning and experimental device reads. It cannot write to a device.

## AI tone creation and iteration

The primary goal is to let a player describe a new sound to an AI assistant, play it on a Quad Cortex (QC) and refine it by ear. One private, version-controlled YAML or JSON definition follows the sound from the first request through the final save. The QC workflow must work without an H90, a native preset export or custom code for each sound.

Use the [parameter requirements](#parameter-requirements-for-yaml-and-json) when adding a model or changing how a setting is applied.

### Interactive acceptance test

Use one new sound on one explicitly authorized QC working grid. The following is an example of what the player should be able to do.

| Player request | Required result |
| --- | --- |
| “Give me a warm clean amp with a little plate reverb.” | The assistant discovers supported models, controls, ranges, units, defaults and scene capabilities. It writes a standalone definition. Rigzen validates it, previews the plan and applies it to the authorized grid for audition. |
| “Give it a little more drive.” | Revise the same definition and change only the amp gain. Verify the resulting working settings. |
| “Soften the top end.” | Lower the treble in place. Keep the previous gain change and preserve unrelated controls. |
| “Bring up the plate.” | Adjust the reverb mix. All three edits use the same grid without another preset, manual export or rebuild. |
| “Keep this one.” | After separate save approval, save once, switch away and recall. Compare the recalled name and settings with the final definition and check unrelated directory records. |

Before saving, reapply the matching definition and require **zero device writes**. Check that a manual adjustment to a different control survives a revision. If the player and assistant change the same control differently, stop before writing and show the conflict. Resolve any manual differences in the definition before saving.

The CLI and MCP should share discovery, validation and planning. Keep hardware access explicitly scoped to the authorized operation. Report simulation, working readback, persistence after recall and listening results separately. The full hardware test remains open until demonstrated.

Prioritize this workflow and the blockers it exposes. Extend it to the H90 separately. Use existing presets for regression coverage. Collection deployment, [complete rig recovery](#acceptance-test-for-rebuilding-a-complete-rig) and broader device coverage are separate milestones.

### Parameter requirements for YAML and JSON

A player can ask for “6 dB less output” or “a 300 ms delay” and keep the result in one editable definition. Store the intended setting in the control’s declared units. Rigzen owns the conversion to and from device values. The assistant should never have to calculate a knob position.

Use one implementation in `rigzen-core` for discovery, validation, preview and readback across CLI and MCP. Resolve the device, firmware, model, control, mode and scene scope. Expose the unit, range, steps or choices, defaults when known, and whether a control can be inspected, authored or edited live. A known default does not establish the current value or permission to write.

#### Quad Cortex

- For ordinary continuous controls, parse numbers locally and send the supported numeric representation. Reserve strings for declared string controls such as compatible cabinet selectors.
- Validate the unit, finite value, bounds, step rules and mode before conversion. For a standard range, use `raw = ((value - min) / (max - min)) ^ skew` and `value = min + (max - min) * raw ^ (1 / skew)`. Linear controls use skew 1. Resolve named constants from versioned metadata.
- For a declared linear point table, interpolate between adjacent points in the requested direction. Require finite, strictly increasing axes and an in-range input. Apply the table once. Handle switches, choices and tempo sync according to their own rules.
- A new model using supported rules should need only catalog data. Block an unsupported or ambiguous change before sending any part of the revision. Never guess a curve or silently clamp a request.

#### Eventide H90

Resolve the active effect, side and parameter from working metadata. Keep the numeric value, knob position and display text distinct. Allow direct numeric text entry only for verified control and firmware combinations. Room A Mix is the reference case. A numeric display alone cannot establish accepted input syntax. Verify the returned numeric value at the correct address. Stop on a mismatch without trying a second representation.

#### Offline acceptance checks

- With a synthetic −12 to +12 dB control, 0 dB maps to 0.5 at skew 1 and 0.25 at skew 2. Both must decode to 0 dB. Exercise endpoints, intermediate table points and rejection of malformed tables.
- Equivalent YAML and JSON produce the same CLI and MCP plan. A one-control revision changes only that target. Preserve full precision for untouched controls. Reapplying a matching definition, including after display rounding, produces zero writes.
- Simulate a manual edit, a conflict, an unsupported control and wrong-address readback. Preserve independent edits, block conflicts before writing and report unverified results. Keep audition and save separate. Hardware acceptance still requires the [interactive test](#interactive-acceptance-test).

## Capability inventory

Start with the [interactive acceptance test](#interactive-acceptance-test). A player who asks for a compressor in B and a drive in C needs independent bypass on both blocks, a safe signal path during the switch and an explicit save with a matching recall. Passing the insertion test for those models establishes only the first step.

Use [`rigzen inventory`](inventory.md) to check an exact model, control, example or operation. The offline report and MCP tools calculate eight separate stages from the current build and the supplied evidence. Browse the roadmap by test type to separate work that runs offline from isolated device checks and tests that need playing, listening, a controller or a second rig. Missing inputs leave the corresponding counts unknown.

| Area | What a player should be able to do | Evidence still needed for full coverage |
| --- | --- | --- |
| QC models and parameters | Describe a sound in musical units and revise any supported setting. | Resolve unreviewed domains, multiple prerequisites, special selectors, assets and configuration limits. Measure changed values, unchanged repeats and reversals. |
| QC scenes and switches | Switch between sounds while keeping other scenes intact. | Check every bypass and parameter address, then groups, momentary actions, labels and expression ranges. Verify the physical controls separately. |
| QC chains and routing | Rearrange blocks while both branches keep passing signal. | Exercise assigned blocks, more split modes, external ports and audio continuity. Check additional layouts after reopening. |
| H90 algorithms and routing | Choose a pair, route it and adjust the intended active knobs. | Test new pairings on the device, including explicitly unmapped copies. Verify timing modes, selectors, knob ranges and recall for each layout. |
| H90 performance | Change a controller mapping without disturbing the others. | Verify draft changes on the device, including endpoint preservation, HotSwitch and expression response. |
| Save, recall and reopen | Keep a revision and resume editing it later. | Exercise missing saved fields and compare every recalled property. Verify existing sounds, conflict recovery and slot management separately. |
| Combined rigs and MIDI | Choose the right program on both devices in one action. | Observe native per-scene messages independently, both selections and recovery after partial delivery. |
| Backup and recovery | Rebuild the complete rig on clean devices. | Recover all dependencies, interrupt and resume a restore, then compare every destination on a spare rig. |
| Audio measurement | Compare the audible result at a matched level. | Verify known signals, meters, external paths and listening with a player. |
| Firmware and migration | Know what will survive a device update. | Compare inventories and defaults, migrate without losing settings and recheck affected operations on the new firmware. |

The latest replay on CorOS 4.1.0 and H90 firmware 1.13.3.91 indexed 14,526 rows in 23 groups, including three managed sounds. It covered 599 QC blocks, 8,339 declared block parameters, 911 H90 knob readings on 38 examples and 42 H90 saves. The 12 QC save and recall trials include a variation from an adopted preset and another from a reopened preset. Seven saved presets had a verified new visit. Six of those visits included a settings change and a zero-request repeat. Of the 76 workflow checks in ten areas, 38 derive their status from inventory evidence and 38 describe the scope of the implementation. These different tests cannot measure overall completion.

For each new discovery, add its product check or a reason it remains unavailable, test the failure case with a synthetic input and rerun the inventory. Keep separate counts for declared controls, eligible edits, actual reversals, independently writable save fields and full recalls. The history below records specific tested examples and earlier milestones.

## Current priority

Measure progress by the sounds an assistant can create and the adjustments it can safely make in one session. Existing sounds are regression inputs. Defer additional reconstruction trials, packaging and unrelated device coverage until they remove a specific blocker.

### Shared editing and repeat installation

- [x] [Connect the shared library editor](source.md#edit-a-library-sound-on-one-device) to a single operator-approved session. Require a fresh preview, single-use approval and verified readback. Preserve unrelated manual changes and keep device saves separate from publishing files. Test conflicts, stale previews, interrupted delivery and unchanged repeats with synthetic observations.
- [x] [Resolve independent H90 programs](h90.md#keep-an-independent-h90-program) for all 38 archived pairs. Reopen each YAML without the original library and match all 475 editable controls across CLI and MCP. Simulated save and recall matched for each pair. An identical repeat needed zero configuration operations. Some controls and controller mappings are preserved without being editable.
- [x] Recheck every supplied pair and eligible knob in the [inventory](inventory.md). For 462 knobs, a file revision used the native save probe value and produced one planned working change at the same address. These offline plans do not establish pedal response or exact recall.
- [x] [Edit registered H90 controller bindings](h90.md#revise-controllers-on-an-independent-program) on supported Room, Spring and Rotary layouts. Verify all 11 independent file bindings with synthetic programs. Count assignments separately from ordinary knob edits. Physical control travel remains untested.
- [x] [Review a repeat deployment](install.md) against an earlier installation and recall plus a later independent observation. On an archived three-sound deployment, both H90 entries matched. The QC changed from an unresolved occupied position to a proposed skip only with the original verified history. All seven dependency warnings remained. No configuration writes or independent stored QC bytes were inferred.

### P0 Discover QC controls by firmware

For the first clean amp and plate request, search the models declared by the target and check the reviewed settings before choosing a block. Use the [catalog skill](https://github.com/zendril/rigzen/blob/main/.agents/skills/qc-catalog/SKILL.md) to research a missing control.

- [x] [Create and compare versioned QC catalogs](qc-catalog.md) from existing observations. Verify inheritance, parameter changes, unknown versions, read-only discovery and shared CLI and MCP queries offline. Two 4.1.0 archives agreed on all projected declarations.
- [x] [Create offline tones from the catalog](qc-catalog.md#create-a-catalog-draft). Check 599 grid models and 4,967 generated control keys on the 4.1.0 observation. Verify mixed grids, revisions, no-ops and draft round trips via CLI and MCP.
- [x] Verify the standalone catalog read on an authorized full-size 4.1.0 QC and compare it with both archives. Check vacancy, unsaved work and output state with a read-only preflight.
- [x] [Rehearse numeric edits](qc-catalog.md#verify-individual-settings) on 108 distinct private grid snapshots. Confirm 735 model and control pairs across 113 models reverse exactly on copies. Rehearse 579 insertions, 3,971 numeric adjustments and four shared bypass changes on synthetic grids from the 4.1.0 catalog.
- [x] Verify isolated insertions, changes and exact reversals for 24 numeric settings on Brit 900 Clean, 212 US A-type 00s (M) and Plate on a full-size 4.1.0 QC. Return to a clean vacant working position without saving.
- [x] Apply a catalog amp, cab and plate together on a disconnected QC row. Change gain, treble and reverb mix separately. Verify one write per revision and zero for an identical replay. Confirm exact recovery of all nine starting values and return to a clean blank.
- [x] Confirm four microphone position and distance defaults that differed from the declarations. Check the same unit and insertion bits again before changing them. Verify the four exact reversals.
- [x] Test all 579 eligible 4.1.0 models on a disconnected QC row. Verify 741 distinct shared numeric controls across 575 models, plus exact shared bypass reversals on the other four. Recheck the clean starting grid and unchanged setlist. Expose model trial evidence in CLI and MCP.
- [x] [Discover installed captures and IRs](qc-catalog.md#discover-local-captures-and-irs) by unit and firmware. Use name-based selection in CLI and MCP drafts and verify file swaps on the QC for both capture generations and all eight IR loaders. Confirm one write each for gain, second IR and capture revisions and zero for an identical repeat.
- [x] Extend [isolated hardware coverage](qc-catalog.md#coverage-on-coros-410) to all 599 draft models. The final 20 added 97 verified numeric controls across 17 blocks and shared bypass on three sends. Looper X accepted three numeric edits. Its bypass did not change.
- [x] [Run a full catalog regression](qc-catalog.md#check-the-full-catalog-offline) with an expected model count. Exercise each of the 599 models and 75 mixed serial grids, including file choices, stale approvals, zero-write repeats and YAML round trips. Keep synthetic planning separate from hardware evidence.
- [x] [Create and edit a connected catalog tone](qc-catalog.md#edit-a-connected-catalog-tone). On a full-size 4.1.0 QC, place Parametric-3 on row 1 and apply three successive MCP revisions with one, two and one setting requests. Reject consumed previews and verify zero writes on exact replay. Return to the original vacant position with all 256 directory entries unchanged.
- [x] [Verify connected placement and a revision for all 599 models](qc-catalog.md#connected-coverage-on-coros-410). On a full-size 4.1.0 QC, check 592 numeric changes and seven bypass changes across 221 trials. Confirm zero writes on every repeat and return to the original blank with all 256 directory entries unchanged.
- [x] [Verify 1,041 additional shared controls](qc-catalog.md#test-switches-and-dependent-controls) on 404 models, including 162 that require a particular mode. Block two Multivoicer choices that also changed unrelated controls. Rehearse the full catalog with the completed trial evidence.
- [x] [Verify both microphone menus](qc-catalog.md#verify-a-cabinet-menu) on two cabinets. Change each channel independently on a connected tone and restore the first channel's original choice. Check positions, distances and polarity on another cabinet.
- [x] [Check shared cabinet controls](qc-catalog.md#verify-cabinet-levels-and-room-controls) on CorOS 4.1.0. Verify both microphone levels and bypasses across 174 cabinets, room switches on 50 of them and size on four visible IR loaders. Of the 800 verified addresses, 704 added new working keys.
- [x] [Identify untested numeric controls](qc-catalog.md#target-missing-numeric-tests) per model, distinguish insertion and adjustment evidence, and rehearse only pending adjustments. Require independent readback for both directions on new targeted trials.
- [x] Verify an adjustment and exact reversal for all **4,079 eligible shared numeric controls** across 592 models on a full-size 4.1.0 QC. Replay the model journals and confirm zero missing keys. The other seven models passed shared bypass trials.
- [x] [Edit all eleven parametric band gains](qc-catalog.md#adjust-a-parametric-eq-band) by value and by scene. Verify a two-gain revision, a repeat with no writes and an exact return. Verify shared block bypass on an optical compressor and both individual mic switches on a factory cabinet.
- [x] [Verify a generated control by scene](qc-catalog.md#verify-a-numeric-setting-by-scene). Test Myth Drive gain on A without changing B through H, restore it, then revise it on a connected two-split tone by scene.
- [x] [Draft coupled controls](qc-coupled.md) offline, including two complete Multivoicer groups, eight Looper X choices, delay settings with two required switches and named modes. Reject incomplete or contradictory prerequisites.
- [x] [Verify eight Looper X menus](qc-coupled.md#configure-looper-x-without-starting-it) on the disconnected row. Test 49 alternatives and their exact reversals with no recording or playback. Check CLI and MCP discovery with the resulting evidence.
- [x] [Test several controls by scene](qc-catalog.md#verify-several-scene-controls-together) on a disconnected row. Verify both generated drive models, six numeric controls and two switches. Replay scene and shared evidence independently.
- [x] [Revise two Multivoicer groups](qc-coupled.md) on one QC block. Verify Big Unison, Off with four interval restorations, MIDI channel 1 and Off. Each repeat required zero requests. The original working grid was restored byte for byte.
- [x] [Assign 66 scene settings under a fixed parent](qc-dependent-scenes.md) across 60 QC models. Change and reverse 33 named choices and 33 numeric controls on A, preserve the parent and other seven scenes and restore the original blank. Replay all 11 trials.
- [x] [Verify a cabinet with measured defaults](qc-dependent-scenes.md#verify-numeric-controls-with-measured-defaults). Check nine numeric settings using shared readbacks and both microphone polarity switches in a separate trial. Each test restored the original blank.
- [x] [Verify 4,512 scene controls across 553 models](qc-catalog.md#connected-scene-coverage-on-coros-410), including the fixed-parent and cabinet trials above. Preserve the other seven scenes, reverse each adjustment and verify a clean return. Compare the CLI and MCP reports for all 599 grid models.
- [x] [Expand shared bypass to 560 of 599 blocks](qc-catalog.md#coverage-on-coros-410) on CorOS 4.1.0. Verify 542 additional reversals and clean returns. Keep the 22 bypassed insertions and 17 special models out of the ordinary trial queue.
- [x] [Verify scene bypass for 547 generated blocks](qc-catalog.md#verify-bypass-by-scene). With the ten registered models this gives 557 of 599 blocks. Replay the shared and scene journals independently. The three Send models with shared bypass remain outside scene scope.
- [x] Check 18 further [scene bypasses](qc-catalog.md#verify-bypass-starting-from-a-bypassed-insertion) and six right-channel delay controls that depend on two switches. Verify both shared and scene settings for each delay control. Keep the two observed failures on bypassed insertions out of verified coverage.
- [x] [Test 362 additional scene settings](qc-catalog.md#connected-scene-coverage-on-coros-410) before the cabinet pass. Verify the 227 earlier shared settings, 85 that need a specific mode, six right-channel delay controls and 44 Sync switches. Keep each Sync switch’s two dependent values shared and unchanged.
- [x] [Verify 796 cabinet and IR settings by scene](qc-catalog.md#verify-cabinet-levels-and-room-controls). Of these, 706 added new scene coverage. At that stage, 5,748 of 5,840 shared control keys supported scene edits. Four factory microphone selectors were counted separately.
- [x] [Change microphones on both channels](qc-catalog.md#verify-a-measured-microphone-pair) of all 174 tested cabinets. Verify one alternative and exact return per channel on 172 cabinets. Keep the full menus on the two earlier cabinets separate. No microphone scene choices or listening checks are implied.
- [x] [Verify five hidden room controls](qc-catalog.md#verify-hidden-room-settings) on 52 cabinet and IR models. Confirm all 260 shared reversals, restrict settings to the observed choices and leave files and modes untouched.
- [x] [Assign Sync by scene with multiple dependencies](qc-catalog.md#keep-a-group-of-timing-controls-shared). Verify the other 17 switches in the 61-switch set, preserve all 59 shared dependencies and reverse A without changing B through H.
- [x] [Test hidden delay and reverb settings](qc-catalog.md#test-hidden-delay-and-reverb-settings) on 25 models. Verify 173 shared controls with exact readbacks and reversals, including dynamics and modulation controls across 14 models each.
- [x] [Compare all 8,339 parameter addresses](qc-catalog.md#connected-scene-coverage-on-coros-410) across the 599 models after these trials. Verify that the 777 additional working settings and 17 additional scene settings preserve the earlier coverage. That pass recorded 6,621 editable addresses and 5,765 scene settings. The new working settings allow only the measured values.
- [x] [Verify 465 more scene settings on 93 models](qc-catalog.md#connected-scene-coverage-on-coros-410) across 32 batches. Restore scene A, preserve B through H and return to a clean vacant grid. At that point 43 shared-only settings remained outside the 348 microphone selectors.
- [x] Verify [six more scene controls](qc-catalog.md#connected-scene-coverage-on-coros-410) across Minivoicer, Dual Delay, Glitch and Misha Laser. Four hardware trials on CorOS 4.1.0 preserved the other scenes, the vacant working grid and the directory. At that point 37 shared-only keys remained plus the 348 microphone selectors.
- [x] [Check ten more scene settings](qc-catalog.md#connected-scene-coverage-on-coros-410) on the QC. Preserve every dependent, all other scenes and the vacant working grid. Five settings allow exactly two measured menu choices by scene. A separate Phase Doctor stereo link test protected all four right-channel settings. This brings coverage to 6,246 of 6,273 shared control keys. Saved recall and audio remain separate checks.
- [ ] Test further controls and scene scopes, external signal flow, Looper X filter curves and transport behavior.
- [ ] Compare a second CorOS release. Keep the transport gated until separately validated.
- [ ] Resolve remaining overrides, symbolic scales, dynamic controls and scene behavior. Verify plugin availability independently of model declarations and insertion tests.

### P0 Create and refine a new QC sound

- [x] [Author a standalone tone](source.md#create-and-iterate-on-a-qc-tone) using only model IDs, locations and musical settings. Expose names, ranges, units, control scopes, catalog defaults when available and measured insertion values in a verified session.
- [x] Compile the selected route and models, then bind overrides to insertion readbacks. Exercise actual sparse encoders and full readback guards offline.
- [x] Compare the previous definition, the requested revision and the working grid. Carry forward unrelated supported manual changes, stop on conflicting edits and emit no writes for a matching tone. Reject unsupported structural edits without rebuilding the rig.
- [x] Share discovery, validation, preview and revisions between CLI and MCP. Keep the default assistant offline. Limit an explicitly attached assistant to a previously authorized grid and require separate permission for insertions.
- [x] [Name, revise and copy QC scenes](qc-scenes.md) on one connected serial row. Verify a drive and bypass on scenes A and B, a change to B, a copy to H, and a return to A.
- [x] [Insert a delay in an empty cell](qc-chain.md) without disturbing the drive or scenes. Verify a named subdivision change with one request, zero requests on repeat and the final definition after a single creation and recall.
- [x] Set gain across eight named scenes, change one switch on H and return to A. Switch between a synced delay subdivision and milliseconds on the same connected grid.
- [x] [Move, replace and remove a block](qc-chain.md#move-remove-or-replace-a-connected-block) on an existing QC grid. Confirm identical CLI and MCP move previews, change the drive at its new address and preserve other blocks and scene settings throughout.
- [x] [Test linked and parallel edits](qc-chain.md#connected-linked-and-parallel-results) on one working grid. Move, replace and remove on linked serial and lower parallel paths. Switch which upper-branch effect is active on B without emptying the branch. Verify a zero-request repeat and all 256 entries after discard.
- [x] [Extend a connected catalog tone](qc-routing.md) from one row to linked rows and then two parallel amp paths. On CorOS 4.1.0 the second amp gain, mixer level and pan each took one request. Assigning a mixer level to scenes returned to A. Both unchanged revisions sent zero requests. Discarding the test and returning to the original preset restored the working grid and all 256 directory entries. This test covered unsaved edits.
- [x] [Verify a separate save and recall](qc-routing.md#save-and-recall-the-parallel-tone) of a linked catalog tone with parallel amps, mixer levels and pan, and scene changes. Verify a zero-write repeat, one creation, departure and return, the title and all working settings. Preserve the other 255 directory records.
- [x] [Use both pairs of rows in parallel](qc-routing.md) on one connected QC. Add a second split, move both merge points, adjust each mixer by scene, repeat with zero requests and return to the original preset without saving.
- [x] [Validate external I/O and sidechain choices](qc-routing.md#plan-external-loops-and-sidechains) offline. Separate physical port requirements and declared sources from the dynamic device menu.
- [x] [Verify both splits through a save and recall](qc-routing.md#save-and-recall-the-parallel-tone) on CorOS 4.1.0. Move both merges, revise the two mixers and a drive on B, return to A, repeat with no requests, save once and check all 255 other entries.
- [x] [Select and reverse a grid sidechain](qc-sidechain.md#connected-result) with all 13 declared models on a two-block layout. Verify the dynamic menu, flags, zero-write repeats, exact reversal and clean discard. Four models require a separate qualification and a new session with fixed defaults.
- [x] [Save and recall a stereo FX loop](qc-routing.md#plan-external-loops-and-sidechains) on a parallel branch. Revise the loop mix, tone and two drive switches by scene, repeat with no writes and verify the working settings and all unrelated directory records.
- [x] [Move a block between parallel branches](qc-chain.md#connected-linked-and-parallel-results) in both directions, collapse the split, unlink the lower rows and select a sidechain at a second address on the same QC grid. Verify all nine repeats and discard without saving.
- [x] [Switch Normal to Split and back](qc-routing.md#switch-the-row-3-stereo-selector) on the tested two-branch layout. Verify both mirrored tables, a one-request change in each direction and zero requests on repeat.
- [x] [Save and reopen Normal](qc-reopen.md#connected-result) on that layout. Check both selectors across eight scenes, the entire recalled working grid, all 255 unrelated entries and a zero-write repeat. Rehearse one control change offline while preserving the route.
- [x] [Verify departure, recall and reopened edits](qc-routing.md#reopened-routing-trials) for active stereo Split, a block transferred between branches, a collapsed split, an unlinked row and an active sidechain. Each changed one setting, restored the exact recalled grid and repeated both values with zero requests.
- [ ] Verify the audio path for the selected sidechain and external loop with a connected source and return.
- [ ] Demonstrate the complete [interactive session](source.md#work-on-one-authorized-qc-grid) on one authorized QC grid. Start from a new natural-language sound request, retain one version-controlled YAML file and make three successive adjustments based on playing feedback. Verify each readback, including preservation of unrelated settings, and reapply unchanged with zero writes.

### P0 Create and refine H90 programs

- [x] [Discover and draft effect pairs](h90.md#draft-effect-pairs-and-routing) for all 75 algorithms in the observed directory plus Thru. Rehearse both effect positions, routing and revisions offline. In standalone discovery three algorithms have native profiles, 70 have 504 display controls in total and two support shared effect settings only.
- [x] [Test the supported native profiles](h90.md#check-coverage-and-additional-reference-files) through control and assignment edits, unchanged repeats and simulated saves. Keep unsupported values and assignments out of working and saved programs.
- [x] [Rehearse the two new series pairs](h90.md#trial-a-new-series-pairing) on an assumed-clean private copy. For Room with Spring and Rotary with Thru, compare the simulated saved settings and preserve the working program and 98 other slots. Verify that a real edit marker blocks both trials.
- [x] Verify Room with Spring and Rotary with Thru in separate inactive INIT positions. Both saved readbacks and recalls preserved unrelated programs. On recall Rotary Mix at 20% was one single-precision step higher. Only that measured trial accepts the difference and still reports it. Both trials returned to the original program.
- [x] [Compile native drafts from a private library](h90-native.md) across all 75 algorithms. With up to eight examples per algorithm, the observed library supported 72 algorithms on A and 64 on B. Rehearse both routes, compare assignments and unchanged revisions, and verify simulated identity changes.
- [x] [Adjust individual knobs and existing assignments](h90-native.md#adjust-a-knob-or-an-existing-assignment) offline. The largest tested library supported 376 knobs across 52 algorithms and eight assignment targets. CLI and MCP agreed on all 571 choices. Range and repeat checks covered 2,289 combinations of example, side and control.
- [x] [Rehearse all 5,625 ordered H90 pairs](h90-native.md#check-coverage) in series and parallel. The tested library provided 63 algorithms on both sides directly. Another 12 required explicit controller removal on one side. Check native encoding and unchanged revisions separately from selection and recall.
- [x] [Make a variation from a saved H90 program](h90-native.md#make-a-variation-from-a-saved-h90-program). Verify exact reconstruction, revised routing, unchanged assignments, zero-change repeats and simulated creation for all 98 populated programs in a private playlist. Reject INIT. Recheck adoption, routing, assignment preservation and repeat requests on a later full playlist of 99 populated programs.
- [x] [Rehearse direct H90 slot initialization](h90.md#initialize-an-inactive-h90-slot) without a device. Rebuild an observed INIT with its original identities, simulate replacing one inactive program and verify zero writes on repeat.
- [x] Verify direct initialization of two backed-up, occupied H90 positions on Windows. For each import, match the notification and independent INIT readback, verify the working sound and the other 98 programs remained unchanged, and check that repeat review requires zero writes.
- [x] [Save and recall 38 library programs](h90-native.md#repeatable-hardware-checks) covering all 75 algorithms plus Thru. Verify both routes, 38 returns to the original selection and preservation of all unrelated saved programs. The comparison matched 891 of 911 knob readings and all 311 controller records.
- [x] [Change Hall A Mod Level](h90-native.md#try-a-reversible-hall-edit) from 25 to 50 on a recalled library program. Verify zero writes on repeat, the exact reversal, unchanged assignments and all 99 saved programs. Return to the starting program with identical working data.
- [x] [Refine all 75 algorithms after recall](h90-native.md#working-control-results). Verify at least one effect-specific knob on every algorithm with knobs, plus gain and bypass on Mute. Exercise both sides, unchanged repeats, full reversals and returns. Compare all 99 saved programs during each trial.
- [x] [Keep a private live tone](h90-native.md#keep-one-private-definition) and adjust several working controls through CLI or MCP. Check YAML and JSON round trips, approved changes, zero-edit repeats and protection of external changes with fresh observations.
- [x] [Check all 911 working knob readings](h90-native.md#offline-working-previews) on the 38 archived recalls. Verify CLI and MCP agree for 384 editable knobs and unchanged requests. Keep 527 others read-only and explain why.
- [x] [Test all 384 eligible knobs on the 38 recalled pairs](h90-native.md#complete-sweep-of-eligible-knobs). Verify exact adjustments, repeated reads without another write, restoration, 38 returns and all 99 saved files. These examples provided eligible knobs on 72 algorithms.
- [x] [Extend the H90 working sweep](h90-native.md#additional-connected-controls) to 412 eligible knobs on those examples. Verify 28 more changes and reversals across 18 pairs. Keep the other 499 readings read-only. Inspect the 38 save proposals through CLI and MCP.
- [x] [Check 426 ordinary edit candidates](h90-native.md#control-eligibility-on-a-fresh-selection) on the same 38 selections. Compare CLI and MCP across all 911 knobs. Keep restricted endpoints and inactive modes visible. Preview separate exercises and exact position tests.
- [x] [Verify reversals for 443 knob readings](h90-native.md#reversals-and-measured-settings) on those examples. Of the 441 available for edits after the exercises, 17 have two allowed values. Two inactive Manual controls passed their exercises and remain unavailable for ordinary changes. Verify the CLI and MCP agree on every measured pair and reject intermediate values.
- [x] [Extend working reversals](h90-native.md#additional-verified-timing-and-menu-controls) to all 470 editable readings on the same examples. Compare the 911 readings across CLI and MCP. Require exact positions, repeated readback and restoration before enabling a measured point.
- [x] [Verify Hall Decay, Room Reflection and 17 feedback controls](h90-native.md#feedback-decay-and-additional-points). Verify a third working point on six measured controls. Compare all 911 readings and preserve every earlier edit. All 489 editable readings have working reversals.
- [x] [Verify eleven more working menu readings](h90-native.md#additional-working-menu-points) and replay all 911 readings. Preserve every earlier verified point. Retain the PolySynth Play Style reversal without granting an edit or recommending the same trial after an unconfirmed display.
- [x] [Extend offline native save checks](h90-live-save.md#expanded-offline-save-checks) from 286 to 382 knobs. Preserve the earlier checks and confirm that the remaining 44 lack an independent field on these examples.
- [x] [Check 455 of 470 editable readings offline](h90-live-save.md#expanded-offline-save-checks) against the same 38 recalled examples. Require exact measured points and protect the ten controls with unverified taper fields and the five with nonzero dormant subdivisions. Keep the earlier recall discrepancies visible.
- [x] [Verify offline encoding for 479 of 489 editable knob readings](h90-live-save.md#expanded-offline-save-checks). Check all five inactive subdivisions. Keep the ten unverified taper fields working-only.
- [x] Recheck 504 editable knobs after adding eleven guarded menu fields and four measured working edits. The [offline native probes](h90-live-save.md#expanded-offline-save-checks) passed on 494. Keep ten taper controls protected from saving and retain all three failed recall observations.
- [x] [Inspect an H90 recall with a difference](h90-live-save.md). Verify the edited targets independently, report the dormant subdivision difference and return to the original clean program. Keep the exact recall marked as failed.
- [x] [Save accepted working edits separately](h90-live-save.md). Rehearse and stage an accepted Hall and Thru definition. Verify a single creation, the working data, a separate recall with the changed gain and Hall setting, all other programs and the return to the starting selection.
- [x] [Save and recall live changes across all 75 H90 algorithms](h90-live-save.md#broader-live-save-trials). Beyond the Hall test, verify 38 more creations and returns. The first recall matched the full audition on 36. Report two differences, repeat the comparisons from clean selections, and verify a separate Flanger adjustment.
- [x] [Replay and classify later selections](h90-live-save.md#compare-the-first-failure-with-later-selections) of the exact saved programs. Distinguish the intermittent inactive subdivision from the repeated adjacent scalar. Keep both original failures visible and require a separate audition for any change.
- [x] [Save and independently recall two further revisions](h90-live-save.md#follow-up-recall-tests). Verify all eight changes on Prism Shift and Flanger and all 14 on Glitch and H910 H949. Reconstruct one interrupted save check from its notification and a fresh read without repeating the import. Confirm only the two intended positions changed.
- [x] [Test a saved PolySynth release time](h90-live-save.md#a-recalled-timing-position-differed) with an inactive subdivision. Verify the file, time and subdivision. Retain the different knob position on both selections as a failed exact recall. Block a new save at that measured point and report the reason in the inventory.
- [x] Compare three observations of each earlier discrepancy. Show the rounding and unstored subdivision warnings before saving. Keep both original failures in the inventory even when a later selection matches.
- [x] [Diagnose exact H90 recall differences](h90-live-save.md#compare-the-first-failure-with-later-selections) offline. Separate the dormant VocalShift division, adjacent Flanger scalar and PolySynth position rounding. Preserve all three failed first recalls and the original journal.
- [ ] Obtain independent native saves and separate recall evidence for the ten working controls on HotSawz, Harmadillo and Reverse Reverb. The verified file layout identifies the scalar and companion field. It does not establish the conversion for a new value.
- [x] [Replay the three non-exact H90 recalls](h90-live-save.md) with the original observations. Distinguish a changed inactive subdivision from two edited target differences. Validate candidate revisions against the pinned program offline and keep each failed recall visible.
- [ ] Determine when the H90 recalculates inactive note divisions or rounds an edited value on recall. Keep reporting exact discrepancies.
- [x] [Replace two existing assignments](h90-native.md#adjust-a-knob-or-an-existing-assignment) on a Hall program. Verify the High Level expression range and Size HotSwitch 2 endpoint after a single creation and a separate recall. Preserve all 98 other saved programs and return to the original selection.
- [x] [Revise controller assignments in a draft](h90-native.md#adjust-a-knob-or-an-existing-assignment). Check individual and grouped removal, supported changes after removal, adding a mapping, repeat requests and exact restoration. The library inventory reports each available operation separately. An assigned working knob remains protected.
- [x] [Test all 261 advertised controller targets](h90-native.md#check-coverage) in the H90 library. Verify 112 independent knob changes after removal. Confirm 409 repeated revisions and exact restorations offline.
- [x] Verify four more working controls on the H90. Recheck seven prior edits in the same three sessions. Confirm exact return to the original clean slot and verify all 99 saved programs after each session.
- [x] [Check controller actions on recalled examples](h90-native.md#check-coverage). Verify 122 exact removals and restorations across 217 assigned readings. Of these, 29 allow a knob change after removal. Verify refusal cases alongside accepted changes. Independent live edits on assigned controls remain protected.
- [x] [Classify the 20 unresolved H90 readings](h90-native.md#observed-results-on-113391). Ten synced scalars share the saved subdivision, one differs by one step of precision, four positions differ and five settings lack a verified saved counterpart. None of these observations authorizes a write.
- [ ] Establish exact mapping and reversal for the unresolved controls. Verify assignment behavior with a physical controller. Test sound and response separately.

### P1 Select both devices together

- [x] [Map QC scenes to H90 programs](scene-map.md) in a private file. From a computer, select a QC scene and an H90 program, verify both, repeat with no selection requests and return to the original pair. Check the complete QC directory and H90 playlist. Repeat the complete run with the separately saved Hall sound.
- [x] Verify a five-scene map on Windows. Refresh all four library references after a playlist change. Switch directly between two Hall programs, then between two different effect pairs. Confirm a zero-request repeat and exact return to the starting pair.
- [x] [Observe the QC and H90 without sending an H90 Program Change](scene-map.md#windows-verification). On a preset with empty MIDI tables, switching to B left the H90 in place. The QC USB monitor reported no PC or CC in 30 seconds. A separate return restored A.
- [x] [Distinguish an empty control run from a configured scene test](inventory.md#replay-a-native-qc-scene-trial). Verify readiness through CLI and MCP. Reconstruct the empty-table trial from its original observations. Reject a changed trigger, different input, unrelated journal and duplicate evidence.
- [ ] Establish whether a native QC scene switch can send a corresponding Program Change. Verify the outgoing MIDI separately from the working selections. The existing preset-load test and the computer-controlled scene map do not establish this behavior.

### P1 Keep the accepted sound

- [x] [Reopen a private sound by key](source.md#keep-a-sound-in-a-private-library) through a shared offline QC and H90 session. Check simulated edits and conflicts, separate acceptance from file publication and continue from one independent definition after restart. Verify the CLI and MCP together and stop when a second writer changes the file. Physical save and recall have separate checks.
- [x] [Verify the shared editor](source.md#edit-a-library-sound-on-one-device) on both devices. Open independent library definitions, confirm unchanged requests and accept single working edits. Restore Band Delay on the H90 through a new session with history. Verify a separate QC variation without publishing a library change.

- [x] [Resolve and rehearse an H90 program offline](h90.md#keep-an-independent-h90-program). Build all nine ordered pairs of Room, Spring and Rotary with both routes in synthetic tests. Preserve supported mappings, exact tempo and linked timing fields. Drop the example library, bind new simulated identities, compare saved and recalled settings and repeat without configuration changes.
- [x] [Review supported hand edits](h90-native.md#accept-working-settings-offline) against the pinned program and full working history. Require an unchanged refresh after review for export. Keep live protections and save approval separate.
- [ ] With separate hardware approval, validate independent H90 deployment on a replacement. Check the actual saved readback, working recall, controller response and sound. Track layouts that still require examples.
- [x] [Resolve and rehearse a QC sound offline](source.md#keep-an-accepted-qc-sound). Accept the verified values, remove the synthetic editing history, rebuild on a fresh simulated QC and confirm an exact recall and zero configuration changes on repeat. Identify session and asset dependencies that prevent independent export.
- [ ] With separate hardware approval, verify replacement on a different QC using fresh bindings, save and recall checks and a listening comparison.
- [x] Exercise a separate QC-only save review, fresh preflight, single creation, switch away and verified recall against synthetic device observations. Refuse a changed grid, pending manual differences or an alternate with MIDI.
- [x] With separate approval, save the **same** working sound once on hardware. Verify [five in-place revisions and a real recall](qc-catalog.md#connected-coverage-on-coros-410) against the final private YAML. Confirm the title, settings and file selections after switching away and back. Preserve the other 255 directory records.
- [x] [Reopen a saved QC catalog tone](qc-reopen.md) on the selected preset using the original journal, catalog and accepted definition. Check three edits, a zero-request repeat and a separate variation in a vacant position. Verify the original grid and the recalled variation on hardware. Check manual edit adoption and conflicts with synthetic observations.
- [x] Preserve supported primary latches and a bank-free preset-load Program Change during [adoption](qc-adoption.md). Check the paired variation and its refusal cases with synthetic observations. A protected plugin visit requires identical native catalogs. Two otherwise matching archives failed that requirement when opaque tokens rotated between reads. Actual MIDI transmission remains separate.
- [x] [Adopt an existing QC preset](qc-adoption.md#offline-results) from two matching observations. Recheck two definitions offline, including a parallel layout, and reject duplicate and out-of-order observations.
- [x] [Verify a working revision and a separate variation](qc-adoption.md#connected-variation) from a selected QC preset without its original Rigzen journal. Check the restored source and the recalled copy on the device. This example used Gain with no MIDI or plugins.

## What works today

This table describes the development branch. The public prerelease above has a smaller command set. Hardware results are for Windows, a full-size QC on CorOS 4.1.0 and an H90 on 1.13.3.91.

| Workflow | Status | Scope |
| --- | --- | --- |
| [Create and refine a QC tone](source.md#create-and-iterate-on-a-qc-tone) | Connected edits and separate save verified | Private YAML or JSON, one working grid, incremental CLI and MCP edits, verified discard or explicit creation and recall. Playing and listening acceptance remains open. |
| Inspect, compare and draft tones | Available offline | CLI and read-only MCP use the same captured data, control ranges and coverage reports. |
| Versioned sources and collections | Verified offline | Rebuild standalone JSON and YAML definitions, revise supported controls and assignments, trace shared programs and check dependencies. |
| Discovery, capture and inventory | Windows verified | QC working grid and local directory, H90 working program and 99 saved files. Direct QC saved-file extraction remains open. |
| QC copy, editing and undo | Windows verified for supported controls | Native copy to a vacant position, guarded amp, pedal, EQ and Gain edits, and reverse-order working undo. |
| [Standalone H90 program selection](h90.md#recall-a-matching-saved-program) | Windows verified for three layouts | One guarded Program Change per selection. Check the source, supported working settings, notifications and every saved program. |
| [Standalone H90 installation](h90.md#reviewed-effect-layouts) | Windows verified for three series layouts | Create Room with Thru, Spring with Thru or Rotary with Spring, one program at a time. Check saved files, other positions, supported assignments and active recall. |
| [H90 library creation and recall](h90-native.md#observed-results-on-113391) | Windows verified for 38 pairs | All 75 algorithms across 19 series and 19 parallel programs. Full knob comparisons matched on 30 programs. See the remaining differences before choosing edits. |
| [H90 working controls](h90-native.md#additional-working-menu-points) | Windows verified for all 75 algorithms | On 38 representative pairs, 504 of 911 knob readings were editable with verified reversals. Of 56 measured position controls, 50 offer two points and six offer three. Offline save probes passed for 494 readings. |
| [Save the accepted H90 sound](h90-live-save.md) | Windows trials across 75 algorithms | All 42 creations verified. Of the first recalls, 39 matched completely. Three had [working differences](h90-live-save.md#a-recalled-timing-position-differed). |
| [Paired scene selection](scene-map.md) | Windows verified from the computer | Select a clean QC scene and a supported saved H90 program. Both devices are checked again on a matching request. |
| [QC block bypass](qc-catalog.md#verify-bypass-by-scene) | Windows verified within scope | Shared bypass on 560 of 599 models and scene bypass on 557. Ten use registered addresses. Isolated assignment trials change A while preserving B through H. |
| [Connected chain editing](qc-chain.md#connected-linked-and-parallel-results) | Windows verified with [selected saved layouts](qc-routing.md#reopened-routing-trials) | Move, remove or replace eligible blocks. Transfer between parallel branches, collapse a split and unlink the lower row on verified layouts. |
| [Connected QC routing](qc-routing.md) | Windows verified through save and recall | Extend a drive to linked rows and parallel amp paths. Revise gain, mixer level, pan and scene balance. Recall the saved tone and verify the title and settings. |
| [Shared library editing](source.md#edit-a-library-sound-on-one-device) | Windows verified on two sounds | Adjust QC Gain or H90 Band Delay from an independent definition. Check changes, readbacks and repeats in an authorized working session. |
| [Data-driven authoring](source.md#make-a-variation) | Verified offline | Compose independent sources, reuse blocks on known layouts and add variations to a new collection. Check model coverage, control permissions and shared roles. |
| [Single-row QC construction](qc-usb.md#build-an-unsaved-qc-grid) | Windows working readback verified | Two layouts cover stereo and mono cabs, primary latch, graphic EQ, VCA compressor, effect loop and on-load MIDI. Saving and recall of these layouts remain open. |
| [QC port trials](qc-usb.md#rebuild-stored-ports-from-one-yaml) | Windows study and offline standalone workflow | Thirteen blocks and all scenes matched a linked serial definition, then three port changes matched the reference. No signal path, save or listening claim. |
| QC construction, save and reload | Windows verified for the tested rig | Both amp paths, eight scenes, levels, switches, bypass, one preset-load PC, a named save and actual H90 selection after returning. |
| [One reviewed QC installation](qc-usb.md#install-and-verify-a-paired-qc-preset) | Windows verified for the tested rig | One run selected a vacant position, built and saved the preset, switched away and verified the returning grid and automatic H90 recall. |
| [Two-program H90 installation](install.md#review-two-h90-programs-together) | Windows verified for the tested pair | One ordered run checked the first save before the second. Fresh observations verified both active programs. |
| [One combined installation](install.md#review-one-complete-installation) | Windows verified for the tested rig | One uninterrupted run verified both H90 saves and direct recalls, [selection notifications](h90.md#check-selection-notifications), the QC build and save, and both devices after switching away and back. |
| [Full trial audit](install.md#audit-a-complete-rig) | Windows observations and offline replay verified | Separate vacant destinations, fresh recall of both roles and a manual scene pairing. Only the intended QC record and two H90 programs changed. |
| [Complete clean-target acceptance](#acceptance-test-for-rebuilding-a-complete-rig) | Open | The separate-slot demonstration kept earlier sounds in place. A demonstration with the sounds absent remains open. |
| Recovery and audio | Partial | Verified backups of observations, local revisions and supported undo. No general device restore, automatic rollback or listening verdict. |
| Other firmware, models and platforms | Partial | Cross-platform offline builds. Other device firmware and macOS hardware need separate validation. |

### Data-driven authoring and installation

A new sound that uses known capabilities should need only a definition. Reuse the same compilation, capability checks and verification for every collection. Require evidence for each new device operation. Keep read-only MCP and legacy recipes compatible.

- [x] Use the [versioned H90 model registry](h90.md#reviewed-effect-layouts) to resolve identities, control domains, working switch names, knob assignments and supported creation layouts. Test both sides against simulated imports and independently decoded files.
- [x] Recall existing Spring, Rotary with Spring and Room programs on the pedal. Check the source, active controls, supported performance settings and all saved programs after every selection.
- [x] Create Spring and Rotary with Spring on the pedal. Verify the new saves and their active settings after recall. Preserve the other programs.
- [x] Inspect the H90 [target catalog](install.md#look-up-models-and-controls) by effect. Keep observed names and usage counts independent of registered control and creation support.
- [x] [Rebuild saved H90 layouts offline](install.md#check-saved-h90-programs-against-the-registry) from a complete target capture. Count aliases separately, compare active evidence only for the selected program, and report unsupported algorithms, assignments and import routes without exposing program identities.
- [x] Resolve [effect requirements](install.md#survey-possible-destinations) from the two actual sides of every declared program. Report missing references by slot and keep the complete target catalog check.
- [x] Support [existing H90 references](install.md#stage-one-qc-preset) in a QC plan with exact native layout reconstruction and independent working evidence. Require strict byte comparison for all new imports.
- [x] [Check existing H90 references](install.md#check-existing-h90-references) across a collection. Reuse an observation for shared roles on an unchanged playlist and separate missing selections from blocked programs. Check the manual role independently.
- [x] Derive QC model and control support from the [versioned registry](install.md#look-up-models-and-controls). Compare inherited catalog declarations and distinguish display scales, switches, selectors, protected defaults and unreviewed models. Keep numeric editing and construction permissions separate.
- [x] Encode and rehearse add-only QC primary footswitch assignments and explicit latching. Verify the separate fields, omitted mode and preservation of unrelated settings on synthetic grids.
- [x] Verify a [primary assignment and automatic latch](qc-usb.md#build-an-unsaved-qc-grid) in one working update and an independent read on the full-size QC. Keep shared groups, secondary roles, custom labels, missing mode and momentary creation blocked.
- [x] Reproduce both protected shared stereo mic levels in native units on hardware. Verify the selected microphones and both level readbacks without inventing display ranges. Resume only the previously unattempted insertion after checking [an interrupted placement](qc-usb.md#check-an-interrupted-model-placement).
- [x] [Author a complete rig in YAML](source.md#author-a-complete-rig-in-yaml). Recompile and compare generated files, verify collection conversions in both directions, review changes in CLI and read-only MCP, and keep schema 1 recipes available for small edits.
- [x] [Combine single-device members](source.md#combine-standalone-members) into portable YAML. Validate the QC message or explicitly add or remap the sole on-load PC in the output. Keep the optional manual program independent.
- [x] [Reuse blocks within a collection](source.md#reuse-blocks-from-a-collection). Keep scene data, reject linked cells and require agreement on the expected DSP layout before standalone export. Leave physical placement and audio verification separate.
- [x] Preview and [compile small YAML variations](source.md#make-a-variation) through the CLI or read-only MCP. Use registered domains for scene changes, new primary latches, effect controls and performance settings. Preserve all unrelated settings.
- [x] [Vary QC row levels](source.md#change-qc-row-levels) through the CLI or read-only MCP. Check the role, model, control and scope for inputs, mixers and outputs. Preserve routing, dependencies, other scenes and both H90 candidates.
- [x] Support [QC-only readiness](install.md#check-creation-coverage) when MIDI is empty. Block an unpaired active PC 0. Rehearse the inspection and save review without H90 access or a detour. This route has no automatic recall proof.
- [x] Report [capabilities for each model, control, route, assignment and program](install.md#check-the-controls-in-one-sound) through the CLI and read-only MCP. Separate representable settings, editable fields, supported installation operations and physical verification.
- [x] [Vary Room assignments](source.md#vary-a-room-assignment) with checked Diffusion endpoints and explicit Mix CC addition, range edits and removal. Verify both endpoint representations and restore the original after reversing an addition. Keep earlier proposal and YAML protections intact.
- [x] [Add a standalone source](source.md#add-a-variation-to-the-library) to a new collection. Share identical programs, reject conflicts, detach changed roles at chosen logical slots and check every earlier member and setting.
- [x] [Summarize a collection](install.md#find-missing-support-across-a-collection) by grid model and H90 layout. Identify affected presets, unresolved footswitch modes, missing scene bypass operations and blocked program roles. Keep source coverage separate from target and physical checks.
- [x] Rebuild a single-row QC working grid from YAML on another vacant position with a stereo cab, primary latch, effect loop and preset-load message. Check the complete working settings independently, every QC directory record and the full H90 playlist. This was an unsaved Windows trial without an audio or recall check.
- [x] Rebuild a second single-row working grid with a different amp, mono cab, graphic EQ and VCA compressor. On Windows all seven insertions, 21 shared settings and one preset-load Program Change passed. Two fresh reads confirmed the entire working source except the pending title. The directory and pedal files stayed unchanged. Save, recall and listening were outside this trial.
- [x] Verify a third single-row build on Windows with a mono cab and an active preset-load Program Change of zero. Three model insertions and nine settings matched the rehearsal. Two independent readings agreed, including both protected mic levels in native units. A native comparison against the named source found only title, date and identity differences. The directory and saved pedal files stayed unchanged. The unsaved trial has no recall or audio evidence.
- [x] [Separate model placement from preset installation](qc-usb.md#test-model-placement-separately). Test only supported empty-grid routes and cells, record defaults independently, and keep unresolved source routing and assignments blocked. Check a single row with simulated USB and trace two linked rows without a split offline.
- [x] [Recover a standalone YAML of observed defaults](qc-usb.md#recover-model-defaults-from-an-earlier-build) from a completed Windows insertion journal and the next independent preflight. All 21 later control changes matched the differences. Reject later settings as default evidence.
- [x] [Extract one scene](source.md#extract-a-single-qc-scene) as a separate YAML source with shared settings. Check all eight choices against native values, preserve the selected label, color, bypass and active PC zero, and block ambiguous pairings.
- [x] Exercise all sixteen positions in a linked serial study with simulated USB. Check each sparse request, a late interrupted write, changed routing, independent readback and the complete defaults export.
- [x] [Adapt a sound to a matching QC placement](source.md#adapt-a-qc-source-to-another-placement) as a new offline source. Check every address, preserve assignments and H90 roles and list blocked settings. A rehearsal with independently recovered Windows defaults reproduced all 21 recorded changes in order.
- [x] Verify a linked serial model study on Windows. Two routing operations and thirteen insertions matched fresh reads. An independent capture confirmed the exported placement and unchanged directory. This study used its own routing and omitted the source settings.
- [x] [Compare models across a collection](install.md#compare-qc-blocks-with-observed-defaults) with independent placement definitions. Check matching, missing and conflicting examples, protected settings, bypass and model flags. Keep explicit per-cell placement flag choices in separate derivatives.
- [x] Rebuild a separate linked serial trial on Windows with all eight scenes and thirteen blocks. Check eleven parameter assignments, nine scene bypass assignments, five primary latches, four protected mono cab levels and two protected pitch controls. Two independent readings matched the trial source with no corrections. The title remained pending and the directory stayed unchanged.
- [x] [Reconcile one interrupted Scene A bypass](qc-usb.md#reconcile-an-interrupted-scene-a-bypass) using the exact expected byte change and two later observations. Continue only the unattempted settings. Preserve raw archives across a change in the order of identical primary latch entries.
- [x] [Test port changes separately](qc-usb.md#compare-stored-qc-ports-on-a-completed-trial) on a completed Windows working grid. Three row changes matched independent observations with all settings and directory entries unchanged. Retain explicit switch and model flag choices in the derivative.
- [x] [Build a stored port trial from one YAML](qc-usb.md#rebuild-stored-ports-from-one-yaml) on a simulated device starting from an unrelated preset. Reject other port patterns, MIDI, mismatched placement and saving. The ordinary installer still requires a traced route.
- [x] [Derive a working source with its original ports](source.md#keep-the-source-ports-on-a-working-trial) from an earlier definition, explicit switch choices and matching placement defaults. Offline regeneration reproduced the separately exported YAML byte for byte. All 210 settings and three final port changes matched the recorded Windows plans in order. The independent observations matched without simulated corrections.
- [x] Explain protected grid controls by reason and build method. Count each use and list each affected parameter index per model without counting lane or tempo fields as grid settings.
- [x] [Rehearse entire placements](install.md#rehearse-a-whole-placement) for single-row, linked serial, linked parallel and stored port trials. Require one consistent layout even when the model pool is complete. The ordered requests matched the archived Windows settings for two independent parallel builds.
- [x] Compare the [actual settings requests](install.md#rehearse-a-whole-placement) with historical Windows readbacks. Distinguish scene assignment from value writes, count unchanged required defaults separately and show routing, version, layout and flag differences even for a blocked source.
- [x] [Run one guarded unsaved trial](qc-usb.md#run-an-unsaved-trial) through the same selection, placement, settings and MIDI checks. Audit two separate Windows builds offline with independent QC endpoints, complete saved pedal inventories and regenerated insertion defaults. Reject altered receipts, role mismatches and repeated observations.
- [ ] Exercise the combined `qc-trial --execute` sequence in a single muted session on an approved vacant position. Leave the last grid unsaved for inspection.
- [ ] Confirm the meaning of differing model notify flags, older recompile codes and switch modes absent from legacy sources. Keep deliberate placement choices separate from the original definition.

### Deferred coverage work

- [ ] Establish verified routing and placement rules beyond single-row, linked serial and linked parallel layouts. Keep unexpected ports, sidechains and unobserved DSP layouts blocked.
- [ ] Verify scene bypass addresses, selector changes, mic scales and expression behavior per model. Preserve unresolved third-party assets and symbolic ranges without inferring settings.
- [ ] Characterize omitted switch modes, momentary assignments, groups and labels with independent observations before enabling creation.
- [ ] Add H90 algorithms and side combinations from checked saved and working examples. Verify each new route, assignment layout, import and recall independently. A catalog name alone supplies no control definitions.

### Deferred installation and distribution milestones

1. Complete the clean-target acceptance test, documenting any missing licenses, external assets, independent QC saved evidence and recovery limits.
2. Expand supported device profiles and native editing only with verified settings and preservation checks. Validate macOS hardware and prepare the next distributable release.

## Private profiles and verified captures (0.2 development)

- [x] Open QC and H90 capture folders in the CLI and MCP. Check each saved H90 program against its playlist ID and title, including same-name programs and aliases.
- [x] Show predicted preset-load links, captured QC scene, dirty state, H90 working controls and saved selection separately. Flag missing or unresolved evidence.
- [x] Pin capture manifests, device aliases, MIDI mapping, protected positions and the selected saved slot in [private profiles](profiles.md). Bind recipe previews to the inputs.
- [x] Compare [paired QC and H90 captures](profiles.md#check-a-manual-scene-change) with optional MIDI PC/CC evidence. Distinguish playlist aliases, missing logs and silent inputs in synthetic tests.
- [x] [Check observed preset transitions](profiles.md#check-a-change-of-qc-preset) against explicit preset-load mappings, H90 program identities and optional MIDI windows. Distinguish direct, repeated and intervening messages in archived observations. Keep physical cause unverified.
- [ ] Test the input-only monitor on a verified MIDI path with a known control event and check for missed or duplicate messages.
- [ ] Establish which QC scene changes actually send MIDI and verify the resulting H90 selection. The scene at capture time alone cannot establish a link.
- [x] Compare verified working and saved H90 controls in Room, Spring and Rotary + Spring v3 layouts. Report coverage, exact float differences and unresolved controls separately.
- [x] Compare Spring Type and Tremolo Position using the observed integer encodings, checked on A and B against archived working and saved data.
- [x] Pin historical QC binary exports for protected dependency checks without assigning them a current slot or active scene.
- [ ] Establish stable physical device identities and check complete dependency coverage before live edits.

## Live QC meters

- [x] [Read and compare six QC meter taps](qc-meters.md) in the CLI and MCP. Test peak and median differences, mismatched input peaks, missing readings, full scale and changes of selection with synthetic data. On a silent full-size QC, complete a live subscription and report no frames without changing the working preset.
- [ ] Confirm levels with a player performing the same riff twice and compare the reported differences against the QC display.

## Reamp level comparison

- [x] [Prepare a common DI and compare stereo returns](audio.md) in offline CLI and MCP sessions. Check loudness, full-take peaks, section changes, withheld trims, incomplete files and changed hashes with synthetic inputs.
- [x] Test isolated channel mapping, malformed buffers and shutdown on unexpected signal in synthetic duplex callbacks. Check preview and refusal of noninteractive live requests offline.
- [x] Verify a Windows ASIO session on an isolated full-size QC with the physical monitor outputs muted. Send the same DI to USB 5, capture stereo USB 7/8 with the external loop bypassed and engaged, and cross-check loudness and true peaks offline with FFmpeg.
- [x] Check lane volume and pan across a manual Multi Out to USB 7/8 change on a full-size QC. Verify the effect of a temporary final output cut on the stereo return and check normal routing after manual recall. Cortex Control performed the edits. Rigzen handled measurement and offline checks.
- [x] Verify [automatic recall and temporary routing](sweep.md) on Windows with full-size CorOS 4.1.0 hardware. Rehearse two user presets and one factory preset, check one- and two-row paths and H90 selection, measure over ASIO, verify the exact starting state and compare against the same DI run manually. Recover a partial output edit without playback.
- [x] Test cancellation, stale state, transport failure, unsupported routes and refusal to discard external changes on a synthetic transport. Verify saved grid readbacks and measurement WAVs offline.
- [ ] Test cancellation during an active hardware stream and repeated runs on more devices.
- [ ] Check results by ear at a controlled listening level and compare a player's own DI against the reference.

## Guarded local edits (0.2 development)

- [x] Show candidate and original file hashes or a staging blocker in CLI and MCP plans. Recheck the reviewed ID against fresh file inputs before staging.
- [x] Patch supported QC scene and static controls in native copies, preserving unrelated bytes and checking decoded readback. Block conflicts across devices and flag H90 working differences before staging that program.
- [x] [Stage and recover local files](recipes.md#stage-and-recover-local-files) with exclusive output creation, verified backups and recovery independent of the candidates. Check a combined QC and H90 round trip offline.
- [x] [Compare a manual QC reload](qc-usb.md#check-a-manual-preset-reload) across three archives while keeping saved state unknown. Test matching names and changed opaque bytes.
- [x] [Check a proposed QC destination](qc-usb.md#check-a-proposed-copy) against a pinned plan, a later capture, private identity fingerprints, protected positions and blank record evidence offline.
- [x] Confirm matching identity, working bytes and directory fingerprints across repeated Windows QC reads. Observe explicit false read-only flags on otherwise unmarked records and test this encoding with synthetic reports.
- [x] Confirm the revised classification with two further Windows QC reads. Check a proposed destination offline and reject occupied positions, a name collision and a reused capture. No device copy was attempted.

## Firmware compatibility and rig migration

- [x] Load [versioned QC and H90 profiles](device-profiles.md) at startup. Validate and compare declarations, stage independent local updates and roll back by device. Verify that the exported profiles reproduce the existing capability inventory exactly.
- [x] Build pending firmware reviews, plan verification from checked evidence and preview migration of standalone QC tones, catalog drafts and supported H90 definitions. Test stale identities, omitted settings, mapping conflicts and refusal of unverified hardware access offline.
- [x] [Review dependencies and migration proposals offline](device-profiles.md#review-recovery-dependencies) for one sound or a whole collection. Check private asset hashes, distinguish inherited defaults from explicit values and flag missing models, changed control domains and unsupported releases. Keep installation, entitlement and recall checks separate.
- [x] [Qualify individual profile changes](device-profiles.md#qualify-a-specific-operation) on the same firmware. Rebuild QC copy requests or H90 display choices from private trials, review the digest and replay the evidence before allowing the approved scope. Reject a changed journal, device or mapping. Continue to require a separate review before sending an edit.
- [ ] Qualify each new physical release against its exact identity, transport, declarations, operation readbacks and saved recalls. A pending candidate cannot establish these results.

- [ ] Track compatibility by device, firmware, file layout and operation. Start with the CorOS 4.1.0 handshake and H90 program and assignment layouts. Test old and new codecs and transports in `rigzen-core`, share CLI and MCP validation and keep unverified live operations blocked.
- [ ] Preview migrations of older sources, collections, recipes and native exports to an explicit target. Version Rigzen schemas separately from device firmware. Report changed defaults, missing assets and unsupported mappings. Block lossy conversions and write only to new files.
- [ ] Verify synthetic migrations by rebuilding and comparing scenes, routing, controls, MIDI, assignments and shared program references. Check repeat migration and recovery from untouched originals. Require separate authorized save, recall and independent readback before claiming hardware compatibility.

## Device changes and recovery

- [x] Exercise [guarded QC position changes](qc-usb.md#guarded-preset-selection) with synthetic USB replies. Check the clean source, requested destination kind, fresh working buffer and unchanged directory. Stop without retry on changed state or ambiguous delivery.
- [x] Switch once from a clean named preset to a vacant local position on Windows. Check the new selection, active scene, dirty flag, grid and all 256 unchanged directory records. No edit or save was sent.
- [x] [Discard an explicitly reviewed unnamed trial](qc-usb.md#discard-an-unnamed-trial) on Windows. Check the exact dirty grid, backup and intent before a single position update. Confirm the clean named return, independent readback and all 256 unchanged directory records. Keep ordinary selection restricted to clean sources.
- [x] Verify named preset recall on Windows. The intermediate preset matched the original bytes and selected a different H90 program. The return loaded the new name, clean default scene, all settings and the intended H90 program without a direct program change from Rigzen.
- [x] [Review a native QC copy](qc-usb.md#native-copy-to-an-empty-position), check a fresh working grid and destination under an exclusive session and require a verified source backup before one CREATE. Test changed selections, dropped delivery and altered records with synthetic exchanges.
- [x] Compare a copy attempt offline against the pinned source and a later capture. Require exact preservation of unrelated records and MIDI. Never retry or recall automatically.

- [x] Verify a native copy on Windows, including a separate read and a manual round trip. The original working bytes and all unrelated directory records matched.
- [x] [Edit one active-scene Gain level](qc-usb.md#guarded-qc-edits) on a verified copy. Confirm the exact unsaved working grid and all directory records in a fresh Windows session after an immediate selection or dirty flag mismatch.
- [x] Check delayed dirty flags and a separately reviewed inverse in synthetic USB tests. Verify the inverse preview offline against the independent readback.
- [x] Send one reviewed inverse on a Windows QC. A separate read after interrupted immediate verification showed the clean flag, exact original grid, unchanged MIDI and unchanged directory records.
- [x] Verify three ordered Windows QC edits covering an active-scene amp knob, a bypassed pedal control and a shared filter frequency. All immediate checks and a separate final read matched the predicted working bytes, MIDI and directory records.
- [x] Undo three verified changes in reverse order on a Windows QC. Each immediate read matched the previous working grid. The final step cleared the dirty flag and an independent read confirmed the original bytes, bypass, MIDI and directory records.
- [x] Review ordered amp, pedal and EQ controls on a verified copy. Exercise position and index addressing, shared settings, dirty-grid drift, partial updates and reverse-order recovery with simulated USB traffic.
- [x] Confirm on Windows that a different active preset blocks the edit before the send.
- [ ] Require an approved plan bound to fresh device state and destination checks. Stop on selection changes, ambiguous responses and partial writes.
- [ ] Validate independent readback and recovery on disposable destinations. Keep staged changes distinct from saved state. Do not expose device writes through MCP before these checks pass.

## Offline analysis and planning

- [x] Generate a [synthetic, source-only example](install.md#try-the-synthetic-collection), rebuild one eight-scene dual-amp preset and two H90 programs offline, and verify both pairings and saved simulation files.

- [x] Read Quad Cortex diagnostic JSON and raw CorOS 4.1 presets. Report routing fields, typed values, scene assignments, bypass and MIDI.
- [x] Show selected QC control names, units and conversions. Preserve unknown values in the inspection report.
- [x] Decode H90 program exports and recorded H90 SysEx and QC HID traffic under size limits. Reject malformed or incomplete captures.
- [x] Compare QC scenes and pairs of files. Distinguish a byte change from a change to a decoded field.
- [x] [Report QC switches, bypass, continuous controls and schema 1 gaps](recipes.md#read-only-qc-patch) offline with separate preset-load MIDI and manual pairing context.
- [x] [Count QC grid and lane coverage separately](recipes.md#coverage-by-position), including omitted positions and partial recipes. Observe stereo and mono mic settings, typed native values, stomp mappings, scene colors and expression metadata. Keep unverified ranges out of recipes.
- [x] Check supported control scales, declared steps, switch and selector order, conditional controls and default requirements against a target catalog. Keep unverified symbols, device rounding and dynamic behavior explicit.
- [ ] Resolve remaining symbolic ranges, quantization, dynamic controls, expression semantics, tempo data and required assets before treating a QC patch as rebuildable.
- [x] [Report saved H90 routing, HotSwitch, expression and MIDI assignments](h90.md#saved-routing-and-assignments) with separate observed, absent and unresolved states and explicit editability. Compare program and side properties, controller targets and assignments across files.
- [x] [Reconstruct offline files from an independent source](source.md) with a checked dependency manifest, QC routing and scene assignments, saved H90 settings and separate preset-load and manual pairings. Verify the output files and report from the definition alone.
- [x] [Review source revisions](source.md#review-tone-changes) from schema 1 recipes in the CLI and read-only MCP. Bind each review to the complete definition and selected program. Write only new files.
- [x] Verify [QC scene switches and bypass](source.md#change-an-assigned-qc-switch-or-bypass) and [supported shared states](source.md#change-a-shared-qc-switch-or-bypass) with separate proposals and full eight-value readback. Preserve mic selectors, levels, assignments and unrelated fields.
- [x] [Move a complete existing QC stomp group](source.md#move-an-existing-qc-stomp-group) between indices in a private source. Rebuild the group and check that reversing it restores every native grid byte. Report unsupported device creation separately from invalid source references.
- [x] Review [supported H90 routing and assignments](source.md#review-h90-routing-and-assignments) in source sessions. Keep observed, absent, unresolved and editable settings separate. Check normalized endpoints against reconstructed program data.
- [x] [Isolate one preset](source.md#isolate-a-single-preset) into a source-only collection. Include only its declared H90 roles and rebuild without the other members. Check the output directory in the CLI and preview the file set in read-only MCP.
- [x] [Rebuild a whole collection](source.md#rebuild-the-entire-collection) from its index and independent sources. Verify all members and both program roles from a clean local checkout. Test a zero-valued program change with the value omitted.
- [x] [Review shared edits](source.md#review-edits-across-a-collection) in the CLI and read-only MCP. Export revisions to a new directory in the CLI. Verify every affected preset, including [logical slot moves](source.md#move-a-logical-h90-slot) across manual and preset-load references.
- [x] [Compare source revisions](source.md#compare-two-source-revisions) independently of native files. Distinguish a pairing change, a move with identical program contents and a change to the reconstructed settings.
- [x] [Compare sources with independent files and capture folders](source.md#compare-independent-observations). Check both saved programs, distinguish active selections and report unrelated QC directory and H90 playlist changes. Keep unavailable evidence explicit.
- [ ] Confirm actual model and asset availability, device identities, safe import paths and playlist mapping before installation. Require independent saved-state evidence for the complete rebuild test below.
- [x] Group potential shared H90 programs by identity using supplied QC exports and an explicit MIDI mapping.
- [x] Generate versioned YAML, validate control addresses and preview manual edits, conflicts and already applied changes.
- [x] Render reviewed local H90 files for Room, Spring and Rotary + Spring v3 layouts. Check readback and preserve unedited data.
- [x] Share inspection, scene comparison, link analysis, draft and plan logic across the CLI and local read-only MCP tools.

## Firmware and source installation

- [x] [Plan a managed rig offline](install.md#plan-a-managed-rig) by sound, device, setlist, collection or full layout. Test shared H90 slot moves, manual scenes, blocked destinations and zero additional creations on simulated replay. Keep occupied QC contents unverified and block all replacements.
- [x] [Rehearse clean-device recovery](install.md#rehearse-a-restore-and-resume-it) with separate simulated receivers. Replace either unit or both, recover individual missing sounds and interrupt each save phase. Reopen the private journal, verify checkpoints and reconcile exact results without duplicate saves.
- [x] [Review configuration coverage](install.md#check-configuration-coverage) for the QC and H90 in the CLI and read-only MCP. Distinguish reproducible settings, archive evidence, manual work, unsupported operations and unknowns. Record private setup requirements and report simulated outcomes separately from physical recovery.
- [x] [Check managed sounds in the inventory](inventory.md#check-the-sounds-in-a-deployment). Distinguish standalone portability, simulated reconstruction, reopening, placement and physical replacement evidence. Verify the same filters in the CLI and read-only MCP.
- [x] [Test recovery from a clean checkout offline](install.md#test-a-recovery-checkout). Rebuild the full synthetic rig, replace each simulated receiver independently, preserve the other unit and reapply with zero configuration writes. Check interrupted construction, publication, recall and final verification. Keep measurements from rechecked recordings separate from listening evidence.
- [ ] Verify device-wide settings, installed assets, licenses, controller response and listening results on replacement units before claiming a complete physical restore.
- [ ] Verify a safe switch away and return on replacement hardware without relying on a pre-existing user sound. Require separate approval for any additional persistent writes. Verify interruption recovery against fresh device observations before enabling a live resume.
- [x] [Review firmware and model layouts](install.md#firmware-and-migration) for a full-size QC on CorOS 4.1.0 and the H90 1.13.3.91 profile. Separate version metadata from changed settings and reject unreviewed targets.
- [x] [Rehearse source installation](install.md#start-with-the-collection-alone) from JSON alone in the CLI and read-only MCP. Exercise typed QC control messages, simulated saves and both pairing modes. Verify all outputs in the CLI.
- [x] [Create detached trial sources](install.md#prepare-a-detached-trial) and protect all other collection users. Check a paired rehearsal against copies of target inventories, including a changing shared INIT group and 255 unrelated QC directory digests.
- [x] Distinguish H90 numeric spelling and line endings from unexplained native changes by rebuilding every byte in a separate audit. Keep staging and post-import verification strict.
- [x] Compare supported H90 working routing, properties, target objects and full assignment records with saved files. Require a match alongside the knob checks for creation and recall comparisons.
- [x] Check versioned H90 device and effect replies, a recorded import envelope and a separate archived slot transition offline. Test single-use creation, interrupted delivery, reconciliation and refusal of retries with simulated transports.
- [x] Retain optional private QC directory and model data without extra queries. Check the complete listing, record digests, native key collisions and catalog drift using synthetic replies.
- [x] Verify one read-only H90 target capture on Windows. The identity and effect catalog replies agreed across the read, the complete saved playlist matched an earlier capture and the archive passed offline verification.
- [x] Rehearse sparse QC routing, placement, block bypass, scene messages and feedback offline. Trace supported signal paths and [compare a scratch projection](install.md#inspect-a-qc-working-grid-offline) with an independently supplied grid while retaining unknowns.
- [x] Test [QC staging](install.md#stage-one-qc-preset) against previously installed H90 roles, separate vacancy observations and an unsaved working inspection without simulated fixes. Use synthetic data to exercise conflicting identities, changed records and incomplete settings.
- [x] Verify two read-only [QC target archives](install.md#target-reads) on Windows. The working grid and directory were byte-identical. Every nonempty model `blob` value changed while the remaining extracted catalog matched. Check required model layouts separately and block other changes.
- [x] Establish a verified unnamed starting grid and [apply routing and insertions](qc-usb.md#build-an-unsaved-qc-grid) from source on a Windows QC. Check every placed model, the factory defaults, the grid layout and the unchanged directory.
- [x] [Review creation coverage](install.md#check-creation-coverage) across a collection. Report shared dependencies, unsupported shapes, protected fields and existing settings under changed names. Check an optional archived starting grid without filling defaults from the requested preset.
- [ ] Establish model licensing and external asset availability beyond the tested target. Catalog membership alone cannot establish either.
- [x] Create two H90 programs from standalone sources on Windows in separate, approved single-slot operations. Verify the first saved result before planning the second. Check each notification, saved bytes, every other slot and the active working reply.
- [x] [Review both H90 creations together](install.md#review-two-h90-programs-together). Check the second candidate against the verified successor playlist, stop on a missing response and reconcile an interruption without retrying. Test simulated delivery and audit two prior individual operations offline.
- [x] [Survey candidate positions](install.md#survey-possible-destinations) across two QC archives and an H90 target. Keep unknown records, active or unsupported programs and all original collection declarations out of the candidates. Verify the inventory differences across a recorded installation.
- [x] Validate the combined read-only survey and its host time records on Windows. Confirm continuity of the original preset and H90 working state.
- [x] Prepare one joint review, reject known prior sounds by default, recheck the QC before either import and bind the installed roles to the exact QC sequence. Test both H90 recalls, early stops and replay using synthetic transports.
- [x] [Inspect an interrupted direct recall](install.md#inspect-an-interrupted-direct-h90-recall) with a separate recorded survey. Recheck both imports, the exact intent and any preceding role. Distinguish a later matching program from an unverified delivery. Test both interruption points offline.
- [x] Verify both guarded USB Program Changes in one uninterrupted Windows `rig-install` session on an isolated, confirmed MIDI path. Match each notification pair with an independent working read and verify all 99 saved programs after each recall.
- [x] Verify one continuous paired H90 creation on approved INIT destinations and collect fresh active readback after both saves. Only the two reviewed positions changed.
- [x] Verify both new H90 programs after independent MIDI recalls on Windows. Supported active controls, properties, routing and mappings matched. All 99 saved files and playlist entries matched the final archive after both imports.
- [x] Build and verify supported controls, scene assignments, labels, colors, bypass and a full scene cycle on the unsaved Windows QC grid. End in A and compare every working observation against the reviewed steps. Report missing on-load MIDI separately from the pending name.
- [x] [Set one preset-load Program Change](qc-usb.md#configure-one-preset-load-program-change) on a full-size Windows QC. Verify the exact working bytes, 141 untouched MIDI entries, all directory records and a complete unsaved inspection. The name was pending at that stage.
- [x] [Create the completed preset](qc-usb.md#save-a-finished-build-and-verify-recall) and verify persistence through a real reload on Windows. The QC initially kept an empty working title while reporting the requested directory name. A separate, selection-only run verified both titles after return, complete source settings, the paired H90 recall, all 255 unrelated QC records and the unchanged H90 playlist.
- [x] Combine the component operations into one guarded plan. Recompute that workflow offline against the separate hardware journals, including the interrupted creation and recovery without resending.
- [x] [Rebuild a detached trial from its original selection](install.md#check-a-trial-against-its-original-source) and compare both H90 files after identity binding. Verify the saved settings independently of existing sounds while retaining the checks on other positions.
- [x] Recompute a [complete rig audit](install.md#audit-a-complete-rig) from separate archived operations. Rebuild the same files from standalone source-only checkouts with differing line endings. Keep prior sounds and missing evidence visible.
- [x] Exercise the [manual pairing checks](install.md#observe-the-manual-pairing) offline, including wrong or stale scenes, changed grids, invalid timing, collateral changes and a repeated H90 program.
- [x] Observe the alternate QC scene with the preset-load program still active, followed by manual selection of the other H90 program. Verify the two QC/H90/QC read sequences and recheck the saved playlist.
- [x] Complete one uninterrupted `qc-install` execution on a separate approved vacant position with the H90 roles already installed. All 122 working operations and the save and return passed. Keep independent QC stored-file verification separate.
- [x] [Trace QC changes across archives](install.md#trace-a-preset-across-working-captures) with separate record intervals, session firmware and preset settings. Compare every tracked grid against its source and predecessor, including a record that later reverted.
- [x] [Compare two QC model catalogs](install.md#compare-qc-model-catalogs) against a single source or whole collection. Trace inherited parameter changes and missing layouts to affected positions while retaining the catalog-wide compatibility check.
- [ ] Validate another firmware profile separately, including migration changes to controls, routing, assignments, identities and dependencies. Keep unverified targets blocked.

## Acceptance test for rebuilding a complete rig

A Windows trial rebuilt all three sounds from a source-only checkout in different, previously unused positions. Both pairings matched after save and recall. Each new H90 program had independent program and side identities. All 255 other QC directory records and 97 other H90 programs were preserved. This covers the separate-slot case. The earlier sounds were still present. The interrupted direct recall required independent observations and a separate selection for the second program before starting the QC installation.

A subsequent [combined installation](install.md#review-one-complete-installation) on the same devices passed both direct recalls and the full QC save and return in one run. Two fresh QC reads bracketing an H90 playlist read matched the source settings. The initial search covered one working grid and one saved playlist. Device-wide absence and manual pairing for this run remain unverified.

- [ ] From a clean checkout of a versioned collection and a compatible Rigzen installation, rebuild one dual-amp, eight-scene QC preset and two saved H90 programs. Keep this item open until the complete hardware demonstration below passes.

Start with all three sounds absent from the devices. Use the collection's source definitions and only explicitly declared dependencies such as licensed models, compatible firmware and external assets. The rebuild must work without native reference files, any other private exports, cached or embedded copies of the sounds, vendor backups or another checkout. Use synthetic fixtures in the public repository.

1. Identify unsupported items explicitly before writing. Any missing required behavior keeps this test open. Use only authorized safe destinations and protect all other material.
2. Create the preset and both programs from source, save them, recall them and collect fresh readback after recall. Verify both amp paths and their routing, all eight scenes, labels, default scene, switches, bypass states, levels and MIDI. Check both programs' settings, routing and assignments, including HotSwitch, expression and MIDI mappings.
3. Demonstrate the two pairings separately. Loading the preset must select its default scene and recall the first program through preset-load MIDI. Select the other specified scene and manually select the second program. Verify both device states in each case and distinguish manual selection from an automatic recall.
4. Confirm unrelated presets and programs are unchanged. Retain private evidence of the rebuild, save, recall, readback and preservation. A plan, a comparison with originals, an inspection report or an offline simulation alone cannot satisfy this test.

## Device reads

- [x] Isolate HID and MIDI transports. Test fragmentation, disconnections, stale replies, changing state and overflow with synthetic data.
- [x] Add explicit discovery and inspection commands for Windows and macOS. Keep ordinary startup, builds, tests and MCP offline.
- [x] Implement repeated state checks, working captures, saved H90 playlist extraction and SHA-256 verification of local files.
- [x] Validate the Windows [QC reader](qc-usb.md) on a full-size unit running CorOS 4.1.0.
- [x] Validate Windows [H90 discovery and readback](h90.md) including current state and saved playlist files.
- [ ] Repeat both physical passes on macOS, including exact MIDI port names and HID exclusivity.
- [x] Read an unsaved QC edit in a separate session and confirm the exact candidate and dirty state.
- [x] [Compare two H90 working observations](h90.md#compare-working-observations) with their saved programs and complete playlists. Distinguish a repeated marked knob difference from unmarked reads or collateral changes using synthetic tests and archive replay.
- [ ] Observe an existing H90 edit and verify that read-only sessions leave it intact.
- [ ] Establish independent QC saved-file evidence without discarding working edits. Keep unknowns explicit.

## Distribution

- [x] Provide a [release workflow](build.md) with platform-specific archives, third-party notices, SHA-256 verification and draft preparation.
- [x] Publish v0.1.0 and verify the five public downloads against the build outputs and SHA-256 manifest.
- [x] Add a [standalone package check](build.md#test-the-standalone-executable) covering the CLI, example installation, both pairing roles and read-only MCP. Exercise the matching local Windows build and prevent unverified archives from reaching the draft stage.
- [x] Exercise collection coverage, composition, an AI variation preview and separate program roles in the standalone Windows executable check. Keep every package subject to the same checks.
- [ ] Choose a project license.
- [ ] Arrange signing and macOS notarization for stable releases.

Keep personal recipes in separate private version control and native backups in private storage. Offline checks cannot establish hardware compatibility, editor import behavior, DSP sound, phase, latency or perceived volume.
