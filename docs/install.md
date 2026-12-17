# Rehearse a source installation

The **source** is the portable JSON described in [Rebuild a rig](source.md). A compatible executable and the declared source files are enough for the first rehearsal. It starts with no sounds in its simulated stores. Set aside exports, backups and previous build products.

Every `source` command works offline. MCP cannot contact a device. The Windows `h90-create`, `h90-install` and [combined rig installation](#review-one-complete-installation) commands have experimental, explicitly gated persistent actions. A Windows rebuild on separate vacant targets passed both pairing checks. The [clean-target demonstration](roadmap.md#acceptance-test-for-rebuilding-a-complete-rig) remains open. For a supported QC preset with the H90 roles installed, start with the [complete installation workflow](qc-usb.md#install-and-verify-a-paired-qc-preset). The standalone CLI also offers guarded QC [selection](qc-usb.md#guarded-preset-selection), [unsaved construction](qc-usb.md#build-an-unsaved-qc-grid), [preset-load MIDI settings](qc-usb.md#configure-one-preset-load-program-change), [copy](qc-usb.md#native-copy-to-an-empty-position) and [control edits](qc-usb.md#guarded-qc-edits).

## Start with the collection alone

Run these commands in a clean checkout of your private collection. Use a new directory for each output. Substitute your own filenames and keys for the examples throughout this guide.

```sh
rigzen source compatibility collection.json --collection --require-supported
rigzen source install rehearse collection.json --collection --out rehearsal
rigzen source install rehearse collection.json --collection --verify rehearsal
rigzen source install rehearse collection.json --preset main --qc-position 47
```

Use `rig.json` by itself for an assembled source. For a single H90 source give an explicit, one-based `--h90-slot`. QC positions range from 0 to 255 and H90 positions from 1 to 99. A simulated position never reserves a destination. Keep all output private, including generated files with placeholders and hashes.

- The QC compiler emits typed instructions for a blank in-memory grid. The receiver checks lane and block placement, assignments, eight confirmed scene passes, bypass, expression metadata, stomp mappings, scene labels and colors, default scene, MIDI tables and a final return to A for inspection. Check `parameter_requests` for the typed parameter subset. `grid_requests` separately exercises port, split, placement, scene selection, label, color and bypass messages through a HID encoder and decoder with simulated replies. The two counts describe message checks, not physical operations. Check `signal_path` for recognized serial and linked parallel routes, active scene assignments and bypass states. Other shapes can require manual review. Protected native values can survive reconstruction without acquiring a guessed knob range.
- A simulated QC save uses the current verified grid. Its CREATE message contains the destination and label. There is no full-grid update or binary preset import. The receiver drops its working copy and decodes the saved record again.
- The H90 receiver starts with a shared INIT program. It checks each compressed import, assigns fresh simulated program and side identities, and reads the saved programs by slot. It preserves the other slots across each transition. `source install h90-rehearse` runs just this part.
- Rigzen rechecks the QC presets after all saves, including shared H90 dependencies. It resolves the MIDI channel and program from the reconstructed on-load table. An active PC 0 survives omission of the zero value. A manual pairing requires a separate selection. Changing scenes alone cannot prove it occurred.

Inspect `simulation.complete`, `hardware_blockers` and each role. The operation receipts and simulated native files are for inspection only. Verification regenerates and compares the folder. No instruction receipt is accepted as a device command. A selected preset review pins the exact input bytes of the collection. Git line-ending conversion can change that input hash and its review IDs even when every generated sound matches. Review again in the checkout you will use.

With a source already loaded in [MCP](../README.md#use-an-ai-assistant), call `inspect_rig` with `{"compact":true,"rehearse_installation":true}`. The response includes `source.firmware` and `source.installation`. Add `h90_slot` only for a standalone H90 program. Restart the session to load changed sources.

## Check creation coverage

```sh
rigzen source install readiness collection.json --collection
rigzen source install readiness collection.json --preset main --capture qc-check --playlist h90-before
rigzen source install readiness collection.json --collection --capture qc-check --blank blank-grid
```

Use `--collection` to see all declared programs, their preset users and every preset affected by a missing writer. The same source-only review appears as `source.readiness` with the MCP rehearsal. Inspect `presets.*.blockers` for QC installation limits, `programs.*.creation_blockers` for H90 writer limits and `presets.*.blocked_h90_creations` for their effect on individual presets. An existing verified H90 program can still be useful when its creation is unsupported. Invalid inputs and unsupported firmware profiles fail before this review.

- Each preset lists paths, scene details and the parameter values the current sparse encoder must leave at their observed defaults. Addresses in the encoder report use zero-based row, column and parameter numbers. These values still take part in the final comparison. An empty list of blockers cannot establish a matching starting grid, entitlements or a safe destination.
- Supply a QC working capture to compare one grid. A target archive also checks catalog entries and microphone defaults. Under `target_catalog.controls`, inspect selector defaults, declared step counts, symbolic scale tokens and which values satisfy a conditional control in each source scene. These checks describe the catalog and the requested settings. They cannot establish device rounding or how a control affects the audio. Optionally pass a later, clean `--blank` archive from that QC and setlist to check the initial routing and protected fields against actual starting values. Inserted model defaults remain unknown until insertion.
- Supply an H90 target archive to check the saved playlist. A renamed program with identical settings still counts as a possible existing copy. Compare the QC grid with its title and the destination of a single matching bank-free Program Change set aside. The channel, message position, routing, controls and assignments still matter. Inspect unresolved slots separately. These relaxed comparisons only help identify prior sounds. Final verification requires the reviewed titles and destinations.

The report has no write mode or executable plan identifier. A single QC grid and a single H90 playlist cannot establish absence across the devices.

## Firmware and migration

This profile targets a full-size Quad Cortex on CorOS **4.1.0** and the H90 **1.13.3.91** installation layout. Compatibility uses explicit assumptions. The QC session checks the connected model and version. The H90 target reader checks firmware and effect references in the device replies. Regular playlist archives lack that evidence.

```sh
rigzen source compatibility collection.json --preset main --coros 4.1.0 --h90-firmware 1.13.3.91
rigzen source install qc-migration collection.json --preset main --capture qc-observed
rigzen source install qc-migration rig.json --qc observed.pb
```

An unsupported target, unknown required layout, inconsistent version tags or newer minimum blocks rehearsal. Review `blockers` and `sections`. The compatibility report can succeed with blockers unless you use `--require-supported`. The checks apply to the requested devices. Older source tags remain intact. Model counts and roles cannot establish installed assets or licenses.

A migration comparison separates `exact`, `version_tags_only`, `settings_changed`, `unrecognized_version_change` and `incompatible_provenance`. Review `differences` and `truncated` even when the command succeeds. The comparison covers the source projection. It does not migrate a device, rewrite tags, establish saved state or authorize a downgrade. For a new firmware profile retain independent before and after evidence, check actual setting changes and validate its transport separately.

### Compare QC model catalogs

When preparing a firmware review, compare two QC target archives against the same source definitions. Either path may instead point to a standalone `model-repo.bin` in a recognized format. A folder must pass archive verification. A loose file only supplies catalog data.

```sh
rigzen source install qc-catalog-diff collection.json --collection --before earlier --after later
rigzen source install qc-catalog-diff collection.json --preset lead --before earlier --after later --require-stable
```

- Review the catalog-wide classification first. This separates compression differences and rotation of every nonempty model token from partial rotation or a change to the catalog definitions or envelope. The report omits opaque values.
- Inspect `required_model_issues` for the affected preset keys and QC positions. Each entry lists dependencies on both sides. Parameter indices are zero-based after resolving inherited controls and overrides. Changes to field names, types, defaults, scales, step counts and switch conditions appear at the affected indices. Missing or ambiguous layouts stay unresolved. A parent can change while a child override keeps its resolved control unchanged.
- Review `presets` for each side's comparison against the supported profile. A stable catalog can still lack a required model or use a different selector default. Conversely, a change outside the selected models still blocks the strict check.

Use `--require-stable` to fail on an unexplained catalog difference, a required dependency change or a failed source check. Omit it for diagnosis. Unrecognized catalogs are rejected either way. This comparison cannot detect the running firmware, establish entitlements, verify device rounding or approve migration. A new profile needs separate validation.

### Trace a preset across working captures

```sh
rigzen source install qc-history collection.json --preset main --position 11 --capture first --capture intervening --capture last
```

Supply 2 to 128 verified working captures in chronological order. The first and last must select the same clean local preset at the tracked zero-based position. Other selections can contribute directory evidence. Rigzen checks device, setlist, time, preset identity for the tracked selections and all 256 directory record hashes.

Read `working_observations` for settings compared with the source and with the previous tracked grid. A numeric `control.delta` is the later value minus the earlier value on a supported display scale. Read `directory_change_intervals` separately. A different directory hash can narrow the interval when a record changed, even if the preset was never selected in between. It cannot date a knob change. An unchanged record does not establish an unchanged working grid. Session firmware, preset tags, working values, physical update history and saved bytes are distinct evidence.

## Survey possible destinations

Check the **whole original collection** before choosing trial slots. Use two clean matching QC target archives at the original preset and a complete H90 target archive. The following example is offline.

```sh
rigzen rig-survey collection.json --before first --check second --playlist pedal
```

- Review `qc.blank_records` separately from `qc.protected` and `qc.unresolved_unmarked`. A blank directory record still needs a live grid check before construction.
- `h90.unclaimed_init_by_sha256` groups inactive INIT positions by exact template. The survey excludes all program numbers declared in the collection, even unused ones. `declared_positions` and `reserved_init_positions` show the declarations and their intersection with INIT. Two new roles need a common digest. Keep the digest private.
- `target_blockers` covers the initial targets and the tested combined MIDI mapping. Check `detour` for the program the original QC preset would select, and `coverage` for individual source limits, external dependencies and possible existing sounds. A matching active H90 selection cannot establish why it was selected.
- No destination is reserved or chosen. Controllers, other libraries, unseen presets and other setlists may still use those positions. These archives describe previous observations.

For a **new Windows read-only survey** with both devices idle and explicit approval, use `rigzen rig-survey collection.json --read survey`. This performs a QC read, an H90 read and another QC read without switching, editing or saving. The folder must be new. Recheck the archives and host read order offline with `rigzen rig-survey collection.json --verify survey`. Use `survey/qc-start`, `survey/qc-end` and `survey/h90` as the three input folders for [preparing one session](#prepare-and-reopen-the-session-offline). Three separately supplied archives cannot prove their relative read order.

## Prepare a detached trial

If protected originals already occupy the logical destinations, create a **separate** trial collection. Choose distinct names and logical slots. This example assumes both roles are present. Omit the two manual arguments for a preset with just the on-load role.

```sh
rigzen source install trial collection.json --preset main --qc-name "Trial Voice" --on-load-slot 73 --on-load-name "Trial One" --manual-slot 74 --manual-name "Trial Two" --out trial
rigzen source install rehearse trial/collection.json --collection
```

The new index uses key `trial` with `qc.json`, `on-load.json` and optional `manual.json`. Repeat the trial command with `--verify trial` in place of `--out trial` to check all outputs against the original selection. Review the original shared users, trial names and translated PC. Other settings and the original collection stay intact. No physical vacancy check happens here.

## Rehearse against inventories

Use previously captured folders. See [target reads](#target-reads) for what they contain. In these examples `INIT_SHA` is the full digest of the exact reviewed INIT entry from the inventory. A familiar title alone is insufficient. An unrelated controller or another preset might still rely on that number. Confirm such dependencies separately.

```sh
rigzen source install h90-inventory pedal
rigzen source install paired-plan trial/collection.json --preset trial --before first --check second --position 47 --playlist pedal --allow-slot 73,74 --init-sha256 INIT_SHA
```

Review the paired `plan_id`, both nested plans, destinations, aliases, dependencies and blockers. Append `--simulate PLAN_ID` to that same command to apply the reviewed sequence to **copies** of the inventories. The H90 target must include identity and catalog evidence. Every role must require a new program. The first simulated import changes the baseline for the next. Replaying the QC reconstruction protects all 255 other directory record digests. The simulator has no saved QC files for those other positions. Both pairings are checked against the final simulated stores. Neither a passed review nor a rehearsal authorizes a multi-device write.

## Review one complete installation

Use this experimental workflow when one QC preset and **both** H90 programs need creation. Use [qc-install](qc-usb.md#install-and-verify-a-paired-qc-preset) if the two H90 programs already exist. The first Windows run verified both imports and stopped during the first direct recall when the MIDI input was active. A separate read confirmed the expected selection. A separate guarded Program Change and readback verified the second role before an uninterrupted `qc-install`. The [notification checks](h90.md#check-selection-notifications) have been tested offline. The entire combined command still needs an uninterrupted run.

The source must specify one bank-free preset-load Program Change at index zero, Scene A on load and another scene for the manual pairing. The current combined profile supports a full-size QC on CorOS 4.1.0, H90 firmware 1.13.3.91, Room v3 into Thru in series, channel 1 and PC 0 for program 1. Other mappings and USB MIDI paths require separate validation.

### Prepare and reopen the session offline

Use the [detached trial](#prepare-a-detached-trial) and [target archives](#target-reads) from above. The QC destination and original position use zero-based indexes. H90 programs use the displayed numbers. In this example the original QC preset at 11 must select a distinct, verifiable H90 program. Both H90 destinations must match the exact reviewed INIT template.

```sh
rigzen rig-prepare trial/collection.json --preset trial --before first --check second --position 47 --via 11 --playlist pedal --allow-slot 73 --allow-slot 74 --init-sha256 INIT_SHA --out session
rigzen rig-install trial/collection.json --preset trial --session session
```

Keep the entire new session private. It contains checked copies of the three target archives, two newly generated H90 candidates, the request, `rig-plan.json` and the relative paths in `rig-evidence.json`. The source stays external. Use the same unchanged source and reopen the session to review again. Preparing another session creates fresh identities and a different review.

- Review `qc`, `h90`, `direct_recalls`, `coverage`, `deferred_checks` and `rig_id`. The detour and both returns must use verified program mappings. A required selector change or known unsupported route blocks preparation.
- When `blocked_by_existing_sounds` is true, a matching or unresolved prior sound prevents execution. For a deliberate trial, `--allow-existing-sounds` during **preparation** accepts this limitation. The flag never permits overwriting a destination. A negative search covers only one QC working grid and one saved H90 playlist. Check other positions, collections, controllers, model licenses and external assets separately.
- Neither command above contacts hardware. The session includes an inventory and a proposed sequence. Actual H90 saved identities, the vacant QC grid and freshly inserted model defaults still require device readback.

### What an approved run can change

**Experimental Windows action with permanent effects.** Review the exact devices, the three destinations, the detour and the MIDI path. Keep external monitoring muted and both devices idle with no pending edits or other clients. Direct MIDI may also affect connected equipment. Only with explicit authorization for the entire sequence, append `--execute --rig-id REVIEWED_ID --muted --confirm-clean --confirm-pc-map` to the `rig-install` preview. One approval covers these operations in order.

1. Claim the new session and recheck the original QC preset and destination. Check the H90 again before each import. Save the load role, verify it and reconcile all other programs before attempting the manual role. Verify both against the final playlist.
2. Recall those two H90 programs directly in role order. Each transition allows one USB Program Change. Verify the exact prior selection twice around the intent and check the active identity, settings, assignments and unchanged saved playlist after each selection. These direct recalls cannot demonstrate the manual QC scene pairing. The selection window allows silence or a verified pair of H90 notifications. Always retain the independent working and saved readbacks.
3. Derive the QC review from the independently verified H90 observations. Require every pre-reviewed QC action and setting to match. Recheck both devices, select the blank slot, construct and check the grid, set its one load message and create the named preset once.
4. Switch to the original preset and back. Verify the corresponding H90 selections, QC source settings and preservation of the other directory records. Reopen the inputs and replay the complete evidence independently.

Installation can stop with one or both H90 programs saved, a changed working selection, unsaved QC edits or a saved QC preset. **Do not repeat or resume an interrupted session.** There is no automatic retry, overwrite or rollback. Keep all files, including partial journals. Use the checks below before deciding how to handle any interruption.

### Check the session offline

```sh
rigzen rig-install trial/collection.json --preset trial --session session --status
rigzen rig-install trial/collection.json --preset trial --session session --verify
rigzen rig-audit trial/collection.json --preset trial --evidence session/rig-evidence.json
```

`--status` lists journal paths and flags recorded intents without intact post-action archives. File presence or a matching hash cannot establish success or non-delivery. `--verify` requires the combined preflight, the individual intents, both direct transitions and the entire installation. For version 2 attempts it also recomputes each direct recall receipt and checks the recorded notification bytes when present. Earlier attempts used a silence-only guard. It rechecks the final receipt if present. `rig-audit` checks the underlying source and observation histories separately. A complete replay cannot establish the origin of a stored QC file, device-wide absence, physical MIDI causation, independent controller behavior or sound quality. Use the same evidence index for the separate [manual pairing observation](#observe-the-manual-pairing).

### Inspect an interrupted direct H90 recall

If `--status` shows an outstanding `recall-load` or `recall-manual` intent with no after-archive, keep the session as it is. Use a separate [recorded survey](#survey-possible-destinations) of both devices, taken after the interruption and before changing selections. Only a separately authorized survey reads hardware. This comparison works entirely from files.

```sh
rigzen rig-install trial/collection.json --preset trial --session session --check-recall later-survey
```

The check replays both saved imports and any earlier completed recall. It requires the original QC preset to remain clean, the reviewed destination to remain vacant and all 256 directory records to match through the two later QC reads. It compares the new pedal observation with the verified playlist, working program, assignments and intent. If present, recorded notifications must also match.

`outcome` distinguishes `requested_program_observed`, `previous_program_observed` and `different_program_observed`. Check this value even on a successful command exit. A missing or inconsistent archive, changed playlist, ambiguous identity or QC drift stops verification. A later selection cannot prove delivery or establish the precise time of the intent. This check leaves `--status` unchanged and cannot grant completion, retry or resume.

## Inspect a QC working grid offline

```sh
rigzen source install qc-checkpoint trial/collection.json --preset trial --capture observation
rigzen source install qc-checkpoint trial/collection.json --preset trial --qc observed.pb
```

Use a verified working archive or raw working grid. Compare `observed` with `remaining`. The first describes what was read. The second describes a scratch copy after applying supported control and assignment changes, block bypasses, labels and colors. A layout conflict leaves `controls_replayed` false. Establish the expected layout and read the actual defaults before evaluating parameter changes.

`projected_exact_match` concerns only the scratch copy. The check does not inject native model defaults, unresolved parameters, expression records or preset MIDI from the source. Those differences must stay visible. A missing MIDI event differs from an active Program Change with value zero. This command cannot authorize a write or approve an unsaved grid.

## Stage one QC preset

```sh
rigzen source install qc-plan trial/collection.json --preset trial --before first --check second --position 47
```

Use two complete, ordered QC observations with the same device, local setlist, selection, working grid, clean state and record digests. Both must support the same kind of target checks. The destination must be demonstrably blank and the name available. `--name` is an optional destination alias for this single-device check. A real filename collision can be checked only when the raw directory is present.

For two QC target archives, examine `preflight.target_evidence`.

- `model_repository_bytes_match` compares the original payloads. The review binds both raw digests even if the extracted definitions match.
- `repository` compares one bounded gzip stream containing one regular tar member, `ModelRepo.xml`, in the recognized catalog format. The offline review accepts identical contents with different compression or timestamps. It also recognizes the observed pattern where every nonempty model `blob` changes to a different lowercase string of the same length, with at least two such fields and all other unpacked bytes identical. The meaning of those fields remains unknown. Partial changes, different lengths, other catalog changes and malformed gzip archives block review. Older opaque payloads require a byte match and provide no layout evidence.
- `source_models` checks required IDs, inherited parameter positions, supported labels and control types against a recognized catalog. For supported controls, the review also checks display scales, units, step counts, switch direction, selector order and conditional relationships. Missing entries, uncertain inheritance or incompatible layouts block staging. An otherwise compatible selector that needs a nondefault setting is listed under `required_selector_changes` and blocks installation separately. Mic defaults and plugin requirements are reported separately. A catalog entry cannot establish a license, an installed asset or a successful model insertion.

These rules also apply to catalog comparisons during vacant and subsequent working observations. They never grant a hardware operation.

For a QC preset whose H90 programs have already been installed, include the final saved target and one working target archive per declared role. Omit `--manual-working` when the preset has only a load role.

```sh
rigzen source install qc-plan trial/collection.json --preset trial --before first --check second --position 47 --installed-playlist final --load-working first-program --manual-working second-program
```

Each working archive must agree with the final playlist across all 99 saved entries. Inspect `installed_h90` for the native encodings, supported performance settings and roles resolved from the rebuilt QC and its declared dependencies. These checks do not import programs or demonstrate what triggered a recall.

Keep the same options for each step. After an authorized manual selection and [vacant-position read](qc-usb.md#experimental-usb-read), or using the after archive from a [guarded switch](qc-usb.md#guarded-preset-selection), add `--vacant start` and obtain a new plan ID. This requires two raw target baselines and a later matching observation of the requested blank position, in Scene A with a clean, structurally empty grid. A blank directory record alone cannot establish the contents of the working grid.

To inspect subsequent unsaved work, repeat that plan with `--plan-id PLAN_ID --inspect-working edited` using a later vacant-position archive. Review `unsaved_inspection_passed`, `working_settings` and `blockers`. This step checks the observed dirty buffer in Scene A without simulating corrections. CREATE supplies the directory name. The working title can remain empty until reload. The target must still be vacant, the directory unchanged and the catalog comparison compatible. A pass does not establish physical freshness or saved state.

If `can_stage` is true, repeat with `--plan-id PLAN_ID --stage qc-stage`. Use `--plan-id PLAN_ID --verify qc-stage` to compare the receipt and working projection. For separate post-save, away and back evidence use `--plan-id PLAN_ID --after post --away away --recalled back`. Check `working_grid_match`. To audit a prior creation with a single baseline, use `qc-audit` in place of `qc-plan` with `--before`, `--position`, the three later captures and any destination alias. Omit `--check` and `--plan-id` for the audit.

For a supported source and a verified unnamed starting grid, [`qc-build`](qc-usb.md#build-an-unsaved-qc-grid) can apply routing, insert models and update supported settings in separately reviewed phases. The `qc-plan` and `qc-checkpoint` commands remain offline. The build command leaves the preset unsaved. When the only pending setting is a single H90 load role, [`qc-on-load`](qc-usb.md#configure-one-preset-load-program-change) can fill the first blank entry after checking the complete build history and installed H90 evidence. Include the same H90 evidence from the beginning. Use [`qc-finish`](qc-usb.md#save-a-finished-build-and-verify-recall) to name the new preset, save once and optionally check a real reload with H90 observations. Independent QC saved bytes and audio require separate checks. Do not remove an intended message from the source to clear a MIDI difference.

## Review two H90 programs together

Select one preset with an on-load and a manual role. Both programs must be Room v3 into Thru in series. Each destination must be a permitted, inactive INIT entry. Use the approved digest and actual slots from the reviewed inventory. These examples only stage and review files.

```sh
rigzen source install h90-plan trial/collection.json --preset trial --playlist pedal --allow-slot 73,74 --init-sha256 INIT_SHA
rigzen source install h90-plan trial/collection.json --preset trial --playlist pedal --allow-slot 73,74 --init-sha256 INIT_SHA --stage pair-stage --plan-id PLAN_ID
rigzen h90-install trial/collection.json --preset trial --playlist pedal --allow-slot 73,74 --init-sha256 INIT_SHA --stage pair-stage
```

Inspect the pair ID, source, slots, both candidates and their dependencies. Import order follows the preset-load role first, even if its slot number is higher. Each candidate has its own detached identities. Any source change, new stage or target change needs a new review.

**Experimental Windows action.** Only after explicit approval of both destinations, confirm the pedal is idle, no other clients are using it and there are no unsaved changes. Append `--execute --confirm-clean --pair-id PAIR_ID --out pair-run` to the last command. This can permanently create two programs. The two imports are separate. A failure can leave just the first saved. The second permit depends on the first notification, full saved readback, unchanged working sound and 98 other programs. Rigzen checks the updated alias group and identities again before the second import. Neither program is automatically selected. The ordered pair of imports passed on Windows, including the independent before and after playlist checks.

- To verify a previous joint run offline, use `--verify pair-run --pair-id PAIR_ID` in place of the execution options. Rigzen compares 97 unrelated saved programs across the whole run. Add `--load-working first-active --manual-working second-active` to compare the two active programs against that final playlist.
- If interrupted after an intent, keep all files. Never repeat a possible import. Add `--after later-pedal` to the offline verification to inspect the last intent against a separate target read. A matching saved file with no reply cannot advance the sequence. An interruption before any intent has no submission record to reconcile.
- To audit two earlier individual `h90-create` operations, replace `--stage pair-stage` with `--load-stage first-stage --load-run first-run --manual-stage second-stage --manual-run second-run`. Keep the initial playlist and pin. The final readback of the first import must also match the baseline of the second. Both optional working observations must use the final saved playlist. Individual stages cannot authorize a joint execution.

An active program observation alone says nothing about which device or user selected it. Keep the separate manual QC scene check open until both device states are observed.

## Audit a complete rig

`rig-audit` joins the two saved H90 histories, their later active observations and the QC build, save and recall. Keep the private evidence index outside your source collection. Paths in this index are **child directories relative to the index file**. Use forward slashes and ordinary directories. Never include evidence in the portable definition.

```json
{
  "format": "rigzen.rig-evidence",
  "version": 1,
  "h90": {
    "playlist": "pedal",
    "init_sha256": "REVIEWED_INIT_SHA256",
    "creation": {"mode": "paired", "stage": "pair-stage", "run": "pair-run"},
    "load_working": "first-active",
    "manual_working": "second-active"
  },
  "qc": {
    "before": "first",
    "check": "second",
    "position": 47,
    "via": 11,
    "installation": {"mode": "combined", "run": "qc-run"}
  }
}
```

For prior individual imports replace `creation` with `{"mode":"separate","load_stage":"first-stage","load_run":"first-run","manual_stage":"second-stage","manual_run":"second-run"}`. For separate QC operations use `{"mode":"separate","phases":"build","finish_root":"saved"}` as `installation`. The phases directory holds the original switch and build journals. The finish root can include a later selection-only recovery. Use the original, unmodified observations. The combined check uses the full source title and both program roles.

```sh
rigzen rig-audit trial/collection.json --preset trial --evidence evidence/index.json
```

The command rebuilds the settings in memory before it opens the target archives. It then verifies every transition from the original stages, notifications, intents and readbacks. Both active program captures must match the final saved playlist and the exact observations used for QC planning. The QC journal must lead to the same source, MIDI message, named preset and H90 return. The report includes prior settings matches, remaining limitations, an audit digest and a separate manual pairing review. A missing or changed required record fails verification.

Use `--saved-qc separate-file.pb` to compare a separately supplied native file. A match verifies its contents. The file alone cannot authenticate independent retrieval from QC storage. Likewise, regenerated files and a passing audit cannot prove an initially empty device or the provenance of the source checkout.

### Check a trial against its original source

Pass both origin options to test whether a detached trial can be regenerated from a particular collection member. You can include the two [manual observations](#observe-the-manual-pairing) in the same check.

```sh
rigzen rig-audit trial/collection.json --preset trial --evidence evidence/index.json \
  --origin original/collection.json --origin-preset lead --manual observation
```

Rigzen validates reservations in the full original collection, then rebuilds the same trial from only the selected JSON files. It takes the new names and destinations from the trial. The derived preset-load PC follows the new load slot. The complete definition must match, including the manual scene and both programs. The `origin` section lists the source and generated file hashes. Its `comparison_id` covers the source comparison. The final `audit_id` also covers the program checks and any manual observations.

For each H90 role Rigzen compiles a new file using the target effect catalog and the original INIT destination scope. No prior program settings or effect references supply the sound. After compilation, it checks the six saved program and side identities for reuse, binds those identities and compares both files byte for byte. The other 97 positions must still match. A missing independent catalog or a non-INIT starting position blocks this check.

A match establishes that the declared sources suffice for the observed result. It cannot establish the checkout's history, prove which files were used during the original run, authenticate a MIDI send or show that similar sounds were absent. Omitting the origin options preserves the earlier report format.

## Observe the manual pairing

Run `rig-observe` with the same source and evidence options for a file-only preview. Review the expected preset, starting program, alternate scene, manual program and `check_id`. The review requires distinct roles and a separate scene.

**Optional live reads.** After explicit approval, close other clients and start with the reviewed preset and its load program active. Use an interactive terminal and append `--observe --check-id CHECK_ID --out observation` to the preview command. Follow its two prompts. First select the requested QC scene and leave the H90 alone. Only after that check succeeds, manually select the requested H90 program and leave the QC alone. No device is switched, edited or saved by Rigzen. A failed check stops the run. Keep the observations for inspection.

Each phase reads the QC, the H90 target and the QC again. Rigzen checks the host read intervals, QC timestamps, unchanged directory and grid, clean scene, all 99 saved programs and the working pedal settings. The second phase is bound to the first. Repeat `rig-audit` with `--manual observation` to check the records offline. Operator confirmations and adjacent readbacks establish the reported sequence. They cannot independently prove the MIDI path or selection cause. A Windows trial verified both observations, first with the load program still active on the alternate scene and then with the manually chosen program on the same scene.

## Stage one H90 program

Start from the detached standalone program. Each permission applies only to the indicated slot. Replace `INIT_SHA`, `PLAN_ID` and `STAGE_ID` with complete values from your own preceding review. A changed stage or a changed archive requires a new review.

```sh
rigzen source install h90-plan trial/on-load.json --h90-slot 73 --playlist pedal --allow-slot 73 --init-sha256 INIT_SHA
rigzen source install h90-plan trial/on-load.json --h90-slot 73 --playlist pedal --allow-slot 73 --init-sha256 INIT_SHA --stage program-stage --plan-id PLAN_ID
rigzen source install h90-plan trial/on-load.json --h90-slot 73 --playlist pedal --allow-slot 73 --init-sha256 INIT_SHA --verify program-stage
```

The plan verifies all 99 files, playlist identities, aliases and a [working comparison](h90.md#compare-working-and-saved-controls) for the selected program. Check `inventory.working_performance` separately from `inventory.matched_working_controls`. A new import requires both to match. An unexplained field or an extra mapping blocks creation even with matching knob values. Existing archives can be rechecked directly. Repeat the plan and stage review if the new comparison changes a review ID. It rejects an unknown or occupied destination, a title collision, an active destination or active alias, possible working edits and missing effect references. An exact program already present can be reported as satisfied. It does not count as a creation.

Review `native_encoding` on already-present programs and historical imports. `exact` means the standalone encoder reproduced the bytes with the observed identity fields. For `algorithm_json_spelling_only` the audit reproduced every byte after taking only decimal-place counts and terminal line feeds from the observed algorithm text. Each formatted number must retain its exact floating-point bits. A different property, mapping, opaque byte, length or padding that the encoder cannot explain leaves `unexplained_native_differences`. The audit never changes source files, candidate bytes or the strict saved-readback check.

The stage uses three fresh identifiers and the checked target dependencies. It includes native local files and `report.json`. A new stage gets a new `stage_id`. Keep the stage private and unchanged. Do not send a file to an editor. Rigzen regenerates and verifies the request internally.

Use these additions to the `--verify program-stage` command for further **offline** checks.

| Arguments | Evidence |
| --- | --- |
| `--simulate-import pedal --stage-id STAGE_ID` | Apply one reviewed import to an in-memory clone. Recheck the baseline and intent, the single transition, the saved program and all 98 other files. |
| `--after saved` | Compare with a saved playlist. Check all bytes outside the known program and side identities, including repeated references. A semantically equal program with different native serialization can fail this strict check. |
| `--after saved --response response.syx --recall recalled` | Also check the slot-change response and a later playlist after recall. The comparison verifies saved files, supported working controls, routing, properties, controller targets and assignments. Opaque data, event timing and recall cause remain open. |

For an existing investigation use `--after saved --audit-import input.pgm90` **instead of** `--verify program-stage`. Supply the exact historical input and the original policy and baseline. To check a recorded outgoing request separately, run `rigzen source install h90-audit-request --playlist pedal --slot 73 --request import.syx --program input.pgm90`. This checks the destination, checksums and the entire decoded payload. Valid compression streams may differ. Neither audit replays a recording or proves Rigzen delivered the earlier message.

## Target reads

**These two commands contact hardware.** Run each only for an authorized observation. Close vendor editors and other clients. Keep each rig idle throughout the read, including any external MIDI sources. Keep private backups before testing any device change. Use new folders.

```sh
rigzen read qc --target --out first
rigzen read h90 --playlist --target --out pedal
```

- The [QC read](qc-usb.md#experimental-usb-read) retains the selected local directory (`setlist.pb`) and the original model repository payload (`model-repo.bin`) from the normal handshake. It adds no query. The raw setlist can contain private identifiers. A second authorized QC read into `second` is needed for a two-capture destination check. Review [the catalog and source layout checks](#stage-one-qc-preset) separately from actual availability on the device.
- The [H90 read](h90.md#experimental-midi-read) checks identity and the effect catalog before and after a stable playlist and working read. The target folder adds `identity.syx` and `effects.syx` to the 99 saved files, snapshot, report and manifest. It contains sensitive device data. One Windows read on H90 firmware 1.13.3.91 passed the stability, reference and archive checks. The separate tests below verified saved files and subsequent independent recalls.
- `rigzen verify FOLDER` verifies a completed archive offline. For historical analysis, `rigzen source install h90-target --identity identity.syx --effects effects.syx` inspects two recorded replies and `--playlist ARCHIVE` optionally checks them against an ordinary playlist. Combining earlier files cannot prove contemporaneous observation or convert them into a current target.

## Windows H90 creation preview and recovery

**Experimental.** Two single-program Windows imports passed saved readback on H90 firmware 1.13.3.91. Each started from a different position in a shared INIT group. Rigzen verified the first result before planning the second against the new playlist. For each import the pedal assigned fresh program and side identities, all bytes outside the identity fields matched, the other 98 saved files and directory entries stayed unchanged, and the working reply was identical. Separate MIDI Program Changes later selected each program. Rigzen checked the active settings after each recall. All 99 files and playlist records matched the final post-import archive. Sound and power-cycle persistence remain unverified.

Only the single-program Windows CLI implementation can deliver a persistent H90 import. It requires a standalone Room v3 into Thru program in series, one reviewed INIT slot, a separately captured full target and an intact stage. The active program must match the supported saved controls and performance data and be outside the destination alias group. Keep the rig idle and confirm any downstream use of the destination separately. No device check provides an atomic reservation.

The following preview uses files only.

```sh
rigzen h90-create trial/on-load.json --playlist pedal --slot 73 --init-sha256 INIT_SHA --stage program-stage
```

Review the program, previous entry and aliases, target, slot, stage and `create_id`. Without all four additional arguments Rigzen cannot submit the import. The action requires `--execute`, `--confirm-clean`, `--create-id` with the exact preview ID and `--out` with a new private journal directory. The confirmation means there are no unsaved edits, competing clients or ongoing changes. Missing edit markers alone cannot establish that. Each invocation covers one explicitly reviewed, expendable destination.

One session checks the full target, writes and rereads a backup, records intent, compares a second full observation in memory and can submit one import. It checks the slot-change reply and attempts fresh saved readback even after an uncertain reply. It never sends a second import, selects a program, recalls a preset or attempts automatic restoration. The local attempt marker beside the stage guards against repeating the same reviewed action from that parent folder. It cannot prevent independent clients or copied stages from sending requests.

If interrupted, **do not retry**. Preserve `create.json`, `before/`, `intent.json`, any `changed/`, `response.syx`, `after/` and `result.json`, the stage and its sibling attempt marker. Missing files can indicate an incomplete operation. For a run with a recorded intent, obtain a separately authorized target observation. Append `--check-run JOURNAL --after OBSERVATION` to the preview. This file-only check distinguishes the previous program, a matching saved candidate, changed working state, unrelated changes and unresolved results. The response is checked separately. The checker never authorizes a retry.

Replan any second program against the new target, with its own stage and authorization. Preserve the first saved program. For subsequent recall checks, use the complete playlist **after the last approved import** as the baseline. Comparing against the first intermediate archive would incorrectly flag the second creation. After each selection, check the working slot, identity, edit marker, algorithm controls and performance settings. The [working comparison](h90.md#compare-working-and-saved-controls) covers only supported fields. Confirm both pairings separately after the QC installation.
