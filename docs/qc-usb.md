# Quad Cortex inspection

## Offline recordings

```sh
rigzen inspect --hid ../private/session.hid
```

The input is a contiguous stream of 129-byte HID reports. Each report has a direction byte (1 from the device, 2 to it), a length from 1 through 126, a flags byte, and padded payload. USB packet captures with extra headers must be converted separately.

The reader assembles the two directions independently. It reports completed messages in completion order with command numbers, known command names, compression and decoded payload sizes. Unknown command numbers remain visible. The report does not contain payloads or device identifiers. It cannot verify integrity from the trailing QC hash, detect every lost middle report or prove that a command succeeded.

The reader rejects missing boundaries, invalid flags, unfinished messages, invalid gzip data, concatenated gzip members and excessive expansion. A recording may contain at most 4 MiB on input, 4 MiB of decoded payloads in total and 4,096 messages.

## Install and verify a paired QC preset

To install two new H90 programs and the preset in the same session, see the experimental [combined review](install.md#review-one-complete-installation).

`qc-install` is the shortest path when the H90 programs are already installed. It uses one review to select a vacant QC position, build from the standalone source, configure one on-load event, save once, switch away and return. It reads the H90 without sending it a Program Change. Use the lower-level commands below for an unsaved audition or for investigating a stopped run.

**Scope.** Use a supported full-size QC running CorOS 4.1.0 with a local setlist, a compatible H90 playlist and the declared assets. One Windows run of `qc-install` verified all 122 working operations on the tested preset, created the preset once, switched away and returned. The returning title, settings, default scene and paired H90 program matched the source. Both H90 programs were already installed when this run started. Use a disposable destination. Mute external monitoring and close both editors. This can create a permanent preset, activate factory levels, and trigger MIDI on connected equipment.

Before connecting, review the [standalone source and firmware](install.md#firmware-and-migration). Prepare the [installed H90 evidence](install.md#stage-one-qc-preset) for every declared role. Obtain two [QC target captures](install.md#target-reads) of the same clean, named preset on its default scene. This will be the intermediate preset for the reload test. It needs one bank-free Program Change to a **different** program on the same channel. The source to install must use default scene A, one supported load event, approved models, supported routing and verified microphone defaults. The original preset supplies no tone settings to the builder.

Before selection or a reviewed round trip, the saved playlist must contain a unique, non-INIT H90 program for the original QC preset. The comparison must support its actual effect layout and resolve its settings. The QC split must also be writable from an empty grid. A traceable path alone cannot establish this. Fresh checks of the active program still run after each selection.

The synthetic example uses zero-based QC destination 47, original position 11 and human-readable H90 program 5. Use values and files from your own review. Omit `--manual-working` for a definition without a second role.

```sh
rigzen qc-install trial/collection.json --preset trial --before first --check second --position 47 --via 11 --program 5 --installed-playlist final --load-working first-program --manual-working second-program
```

Inspect the requested name, model dependencies, destination, both expected on-load events, scenes and `install_id`. A preview has no hardware access. To run the approved workflow, repeat that command with `--execute --muted --install-id REVIEWED_ID --out installation`. The directory must be new. Rigzen checks a fresh H90 playlist before the first switch, verifies the new QC working grid is blank, and derives the actual settings from each block's live defaults. It checks stable working reads after every operation. It returns to A and permits one native CREATE only after the complete grid matches the source. The actual named return must match the source again. The H90 must present the two distinct expected programs, with matching supported controls, performance data and an unchanged saved playlist.

Keep the entire private directory. To check a completed run offline, append `--verify installation --install-id REVIEWED_ID` to the preview command. This recomputes the checks from the observations and intent records. It never executes a journal. `--audit earlier` checks separately executed operations with folders `switch`, applicable `build-routing`, `build-models`, `build-settings`, `on-load` and `finish`. Use `--finish-root other` when the finish folder and any subsequent `post-create` and `paired` evidence live under a different parent. An audit reports separate operations and cannot establish a single uninterrupted run or a pre-build H90 check.

A successful round trip establishes persistence through recall. [Audit both devices](install.md#audit-a-complete-rig) with the installation journals and check the [separate manual pairing](install.md#observe-the-manual-pairing). A separate dump of the QC stored file, a MIDI cable trace, a listening comparison and a manual second pairing are outside this check. The checker compares the other 255 QC directory records and all 99 H90 saved programs. It does not open every other QC preset.

**If anything stops**, keep the journals and inspect the actual devices before continuing. The buffer may be dirty, the save may already have happened, or a switch may have changed the sound. There is no automatic retry, overwrite, rollback or resume. Never run the installer a second time to discover what happened.

## Guarded preset selection

`qc-select` previews a single position change within the same local setlist. Start with two [target captures](install.md#target-reads) of the same **clean, named** source preset. Specify a zero-based position (0 through 255) and either `--vacant` for a blank directory record or `--expect-name "Example"` for a named local preset. A named destination can send its own on-load MIDI and change other equipment. A new position can change the audio path. Keep monitoring muted and leave other controllers and editors idle during a switch.

```sh
rigzen qc-select --before first --check second --position 47 --vacant
```

Check the setlist, source, active scene, position, destination kind and `selection_id`. Only after approving the switch, repeat your preview with the same inputs, a fresh private run directory and the complete reviewed ID.

```sh
rigzen qc-select --before first --check second --position 47 --vacant --execute --selection-id REVIEWED_ID --out run
rigzen qc-select --before first --check second --position 47 --vacant --verify run --selection-id REVIEWED_ID
```

Only the command with `--execute` contacts hardware. It requires exclusive access, checks a fresh observation against the review, records a verified backup and intent, and rechecks the device, full directory, grid, position, scene and dirty flag. It sends one local position update, then polls with read requests. The source and destination archives in a run share the catalog from that session's handshake. Each has separate working and directory reads. The command never saves, edits the grid, sends a MIDI message directly, retries a switch or automatically returns to the source.

`--verify` rechecks the run offline. A position match confirms the observed selection. Check the actual buffer separately. For a vacant position use `run/after` with [the QC installation plan](install.md#stage-one-qc-preset). A blank record can still have working settings or edits. For a named target the readback cannot prove independent saved bytes or recall cause.

If the attempt stops, preserve the run folder and inspect the current selection. An intent marker alone cannot prove delivery. Do not resend automatically. If needed, obtain a separate authorized observation of the current state. There is no device-side lock against a front-panel change.

### Leave a clean vacant position

When the QC is already on an empty local position, use `--from-vacant` with two separate reads of that position. The example starts at position 47 and previews a return to the named preset at position 12. Keep monitoring muted and check the destination's on-load MIDI before approving the switch.

A return from a clean vacant position to a named preset on a full-size 4.1.0 QC restored the original scene A working grid byte for byte. All 256 directory records matched across the switch. Offline replay confirmed the same result.

```sh
rigzen read qc --target --vacant-position 47 --out first-blank
rigzen read qc --target --vacant-position 47 --out second-blank
rigzen qc-select --from-vacant --before first-blank --check second-blank --position 12 --expect-name "Example"
```

Both reads must show an untitled, structurally empty, clean grid on scene A. Rigzen checks the device, observation order, exact working bytes, all 256 local directory records and the model catalog. For another blank position in the same setlist, use `--position 48 --vacant` in place of `--position 12 --expect-name "Example"` throughout. Each target requires its own preview and selection ID.

```sh
rigzen qc-select --from-vacant --before first-blank --check second-blank --position 12 --expect-name "Example" --execute --muted --selection-id REVIEWED_ID --out return-run
rigzen qc-select --from-vacant --before first-blank --check second-blank --position 12 --expect-name "Example" --verify return-run --selection-id REVIEWED_ID
```

Execution checks a fresh backup and rechecks the source after recording intent. It sends one position change. A successful readback requires a clean destination with the exact reviewed name or a structurally empty, clean, untitled grid on scene A for `--vacant`. The directory must be unchanged. Verification checks the archived evidence offline. If the switch cannot be verified, inspect the current position and journal. Rigzen never saves, retries or returns automatically. Both selection modes refuse dirty sources.

## Discard an unnamed trial

**This permanently loses the selected working changes.** Keep the trial if you need to listen, save or inspect it. An archive records what was observed and cannot restore the buffer. Ordinary `qc-select` continues to refuse dirty sources.

Use `qc-discard` only with a reviewed, populated, unnamed and dirty working grid over a blank directory entry. Take a second [vacant-position read](#experimental-usb-read) of the same grid. Use the original observation as `--trial` and the independent read as `--check`. The destination must be a different, named local preset in the same setlist. Check its title, zero-based position and on-load MIDI before proceeding. The example assumes a private archive of a disposable trial at position 47.

```sh
rigzen read qc --target --vacant-position 47 --out recheck
rigzen qc-discard --trial trial --check recheck --position 12 --expect-name "Example"
```

Check the setlist, source position, scene, working digest and destination. Only after deciding to lose those exact settings, mute monitoring, isolate the MIDI path and leave both devices idle. Use the complete discard ID with a new private folder.

```sh
rigzen qc-discard --trial trial --check recheck --position 12 --expect-name "Example" --discard-id REVIEWED_ID --execute --muted --out departure
rigzen qc-discard --trial trial --check recheck --position 12 --expect-name "Example" --discard-id REVIEWED_ID --verify departure
```

Execution takes a fresh observation, checks it against the review, backs it up and rechecks the pointer, identity, dirty flag, scene, full directory and exact grid before one position update. It never saves, deletes a file or sends a grid edit. The new preset can send MIDI. Verification compares the before and after archives, including the clean named selection and all 256 directory records. A stopped run may have switched. Inspect the device and keep the run folder. Do not retry automatically.

## Test model placement separately

If a preset requires unverified routing, switch modes or bypass operations, `qc-study` can test a narrower question. It places the exact models at their row and column addresses on a **separate test layout** and checks the returned defaults. It never applies the source settings, sends scene or MIDI changes, accesses an H90, selects a preset or saves a file. A successful study leaves an unsaved trial with factory settings. It cannot establish that the intended preset sounds or routes correctly.

Use `source capabilities` to review the stored ports, active cells in each scene and proposed port differences in `route.row_inventory`. Choose the shape explicitly. Both shapes require the original columns, supported model tables, no sidechains, default selectors, two matching clean target archives and a later, independently checked [blank working grid](#guarded-preset-selection).

| Layout | Occupied rows | Test routing |
| --- | --- | --- |
| `single-row` | 1 only | Input and output on row 1 |
| `linked-serial` | 1 and 3 only | Row 1 feeds row 3, with no parallel branch or split |

A separate output stored on a row with no input is still a routing difference. A populated row with its own input cannot simply be declared equivalent to a linked one. The test layout is chosen independently. Any other occupied row blocks the study.

```sh
rigzen qc-study sound.yaml --name "Bench" --layout linked-serial --before first --check second --position 47 --vacant run/after
```

Review the source and test ports, model IDs, positions, excluded source behavior, every requested change and the full `build_id`. **Mute all monitoring, including headphones** before executing an approved trial. The names used here are local file and study labels. Nothing is written to the directory.

```sh
rigzen qc-study sound.yaml --name "Bench" --layout linked-serial --before first --check second --position 47 --vacant run/after --execute --muted --build-id ID --out placement
rigzen read qc --target --vacant-position 47 --out independent
rigzen qc-study sound.yaml --name "Bench" --layout linked-serial --before first --check second --position 47 --vacant run/after --verify placement --build-id ID --independent independent --defaults-out defaults.yaml
```

The second line assumes that every request completed and 47 is still selected. After interruption, inspect the journal and take a fresh read before deciding what happened. Do not automatically retry. The normal installer cannot consume the study as a completed installation phase.

Use `defaults.yaml` to [review a separate derivative](source.md#adapt-a-qc-source-to-another-placement) offline. The original routing and footswitch questions remain open even when that rehearsal passes.

### Recover model defaults from an earlier build

A completed model phase in an ordinary `qc-build` run also provides evidence. Use the original arguments and model-phase ID, list any preceding phases with `--previous`, then supply the model journal and an independent read from after insertion and before settings. The verified preflight from the next phase can serve as that independent observation.

```sh
rigzen qc-build sound.yaml --name "Bench" --before first --check second --position 47 --vacant run/after --inspect-models models --build-id ID --independent settings/before --defaults-out defaults.yaml
```

Both verification commands run offline and check every request against its readback. The report separates matching parameters, differences with encoders and mismatched protected values at each block. It also records source and observed layout codes, recompile flags, firmware provenance and bypass differences. For an interrupted and later completed placement, `insertion_readbacks` counts both the verified prefix and the remaining insertions. Check `prior_insertion_readbacks` and `final_phase_insertion_readbacks` for the separate counts. The optional new YAML contains the **observed initial settings** and test layout. It excludes later changes and source MIDI. Treat it as a new, independent starting point for authoring. Use [compare-defaults](install.md#compare-qc-blocks-with-observed-defaults) to check multiple observations across a collection. Only normal installation checks can authorize any subsequent build.

## Run an unsaved trial

Use `qc-trial` for one reviewed trial on a **disposable blank**. It selects one position, builds from the source, checks two more independent QC readings and leaves the working grid unnamed and unsaved on Scene A. There is no CREATE, reload, automatic discard, retry or rollback. For a single construction phase, see [Build an unsaved QC grid](#build-an-unsaved-qc-grid).

Start with two [target captures](install.md#target-reads) of the same clean, named QC preset. Use its directory to choose the zero-based destination. Choose a unique name with `--name` if the source name already exists. This name identifies the intended preset in the review. It does not name the working grid.

These previews are offline. The first uses a QC-only source with empty MIDI. The second declares one on-load H90 program and a manual pairing.

```sh
rigzen qc-trial sound.yaml --name "Study" --before first --check second --position 47
rigzen qc-trial trial/collection.json --preset trial --name "Paired study" --before first --check second --position 47 --installed-playlist final --load-working first-program --manual-working second-program --program 5
```

- For a paired source, provide the [saved and active role evidence](install.md#stage-one-qc-preset). Omit `--manual-working` when there is no manual role. Use `--existing-h90` for supported pre-existing references. `--program` confirms the **one-based** H90 position. It cannot override the declared channel or program. PC 0 remains an active message.
- With empty MIDI and no pairings, omit all H90 options. An explicit `--stored-ports` is available only for the [separate stored port layout](#rebuild-stored-ports-from-one-yaml). Its signal path remains unresolved.
- Review `destination`, `selection`, `placement`, scenes, dependencies and `trial_id`. A preset switch can affect audio and external gear. Close other editors. Keep the devices idle, the MIDI path isolated and monitoring muted throughout. New blocks may briefly pass factory levels.

Only after approving the entire trial, append `--execute --muted --trial-id REVIEWED_ID --out NEW_PRIVATE_FOLDER` to the same preview. Windows execution rechecks the starting state before switching, verifies the blank and derives the actual settings from the live insertions. Each request requires its own matching readback. For a paired source, Rigzen checks the H90 before selection and again between the two final QC reads. The pedal must be unchanged, with known working settings and no edit marker. Rigzen writes only the source's preset-load setting on the QC. It sends no direct MIDI event or pedal write. Testing actual preset recall requires a separate saved trial.

**If it stops, leave the devices alone and preserve the entire folder.** A partial build can be audible or left on another scene. Check the working state and last confirmed operation before deciding what to do. An intent alone cannot establish delivery. Avoid repeating the sequence. After a successful trial, switching away can discard it.

To verify a completed run offline, append `--verify NEW_PRIVATE_FOLDER --trial-id REVIEWED_ID` to the preview. The check regenerates the phase plans and receipts, verifies every intent and observation, and compares the independent final grids to the requested settings including MIDI. The first preflight after model insertion supplies a separate confirmation of `defaults.yaml` for [future rehearsals](install.md#rehearse-a-whole-placement).

For earlier separate operations, use `--audit FOLDER` instead. Put copies of the complete journals in that private folder under the following names. Omit phases without requests. Unexpected entries, missing receipts, interrupted phases and inconsistent targets fail the audit.

| Folder | Evidence |
| --- | --- |
| `switch` | Verified selection of the blank |
| `build-routing`, `build-models`, `build-settings` | Working phases in order |
| `on-load` or `build-ports` | Applicable final phase, if any |
| `qc-after`, `qc-check` | Two distinct later vacant-position observations on Scene A |
| `h90-before`, `h90-after` | Complete target playlists for paired trials only |

Separate audits have verified two Windows builds using this format. Recorded evidence cannot prove physical freshness, a single uninterrupted live session, save, recall or sound. The combined execution path still needs its own Windows pass.

## Build an unsaved QC grid

`qc-build` is an experimental standalone command for a full-size Quad Cortex on CorOS 4.1.0. It constructs one **unsaved** working grid from the source definition. Use a disposable blank position, leave monitoring muted throughout and close other editors. Loading a block can put its factory settings in the audio path. The example below uses a synthetic collection and a zero-based position. Choose your own position using the directory evidence.

1. Obtain two [target captures](install.md#target-reads) of the same clean source and review the [QC installation plan](install.md#stage-one-qc-preset). These captures protect the device, original selection and directory. They supply no tone settings to the builder.
2. Use [guarded selection](#guarded-preset-selection) with `--vacant`, or select the reviewed position yourself and collect a vacant-position archive. The initial observation must show the same device and directory, an unnamed, clean working grid, Scene A, no blocks, no active MIDI, no stomps and a supported starting layout.
3. Use the original `--vacant` observation for every phase. Keep all source, target and optional H90 evidence arguments unchanged. They affect the review ID. A paired collection can use the saved and working H90 **files** from the installation plan. This command never opens the H90.

Preview the next phase offline. This first example uses the observation from the switch.

```sh
rigzen qc-build trial/collection.json --preset trial --before first --check second --position 47 --vacant run/after
```

Review `phase`, `destination`, `catalog_evidence`, `changes`, `planned_midi` and `build_id`. Row, column and parameter addresses in the request list start at zero. Only the next nonempty phase is offered. A phase is one of the following.

- **routing** establishes supported ports and split points. A linked path connects the downstream row first.
- **models** inserts one model at a time into an empty cell. The device provides the defaults. After each insertion Rigzen checks the model identity, native layout, protected settings and every unrelated field. It checks the resulting layout codes before applying settings. Protected shared cabinet levels and pitch parameters flagged for [exact replay](install.md#look-up-models-and-controls) are compared in native units. Selectors, including microphones, must agree with the observed defaults. The builder cannot change them.
- **settings** applies only required changes to supported values, primary footswitch assignments, scene and bypass assignments, labels and colors. When writing scene data, Rigzen checks the current scene and visits the remaining scenes, ending on A.
- **stored_ports** applies only to an explicit [stored port trial](#rebuild-stored-ports-from-one-yaml). It restores three row ports after the complete serial stage has matched.
- **inspect** has no executable requests. Review any outstanding differences, including the name and on-load MIDI. An empty change list cannot certify a complete preset. For a single pending load role, see [the separate on-load command](#configure-one-preset-load-program-change).

Footswitch creation is add-only. Each switch may have one primary target and each target may use one switch. The builder waits until every block is in place, then checks the row, column, zero-based switch and explicit primary role in Scene A. On the tested full-size QC with CorOS 4.1.0, one primary assignment also created an explicit false momentary flag. The builder requires that exact pair in the same readback. It never sends a separate latch message. A source with an omitted mode stays representable offline and is blocked for creation. The builder rejects existing assignments during placement, conflicting assignments, custom labels, shared groups, secondary roles and momentary activation. Any unexpected change to another group, the mode, MIDI, bypass or scene data stops construction. Source-only group relocation does not grant permission to move a switch on a device.

After reviewing the specific phase, confirm that external monitoring is muted and supply a new private run folder. Only `--execute` with the full matching ID, `--muted` and `--out` can open the device. The flag confirms that you muted the audio externally. Rigzen cannot mute it for you.

```sh
rigzen qc-build trial/collection.json --preset trial --before first --check second --position 47 --vacant run/after --execute --muted --build-id REVIEWED_ID --out phase-one
rigzen qc-build trial/collection.json --preset trial --before first --check second --position 47 --vacant run/after --previous phase-one
```

The second command replays the recorded observations offline and previews the next phase. Append another `--previous` for each completed run in order. Use the new phase ID and a new output folder for any further authorized work. The CLI regenerates requests from the source. It never imports the command list or staged preset file. Use the last `step-NNN/after` folder with [`--inspect-working`](install.md#stage-one-qc-preset) to see the full differences.

Each exclusive session starts with a new check of the hardware, directory, catalog, scene, dirty flag and working bytes. After writing the private preflight and each intent, Rigzen rechecks the current selection and grid immediately before sending one update. It checks the complete directory and two fresh grid reads after each update. The original directory must remain unchanged.

On an unnamed working grid, the QC can return the same explicit latch entries in a different order. Trial reads and construction checks allow only a permutation of one contiguous map of distinct, explicitly false modes. Every key must have a corresponding primary assignment on a distinct cell. Custom labels, partial maps, duplicate keys, changes in the assignment list, unrecognized encodings and changes anywhere else cannot use this exception. Each archive keeps its actual bytes and digest. Save, discard and named-grid checks still require exact working bytes.

**Stop on any error.** The grid may be partially edited or on another scene. Keep the evidence and inspect the actual selection before doing anything else. An intent is not proof of delivery. Rigzen never retries automatically, restores an older buffer, switches presets, sends a preset MIDI table, names the working grid or saves it. An interrupted phase cannot be replayed as a completed one. Switching away may discard unsaved work.

### Check an interrupted model placement

Keep the original review and all observations. If the device returned a full independent grid read after **every attempted insertion** and the phase stopped before starting the next one, a subsequent build can review just the remaining models. A missing readback, a later intent, changes to any earlier placement, a changed directory or any unexplained state stops this path. It cannot recover a routing, settings, MIDI or save attempt.

Obtain a separate authorized [vacant-position read](#experimental-usb-read) of the still-selected position without switching, editing or saving anything. Reuse the original command arguments, including the original `--vacant` folder. List any preceding phases first, then the interrupted placement folder, and add `--placement-check` with the fresh read. For example, for a grid needing no routing phase, preview offline with the following command.

```sh
rigzen qc-build trial/collection.json --preset trial --before first --check second --position 47 --vacant run/after --previous interrupted-models --placement-check independent
```

Rigzen regenerates the entire original plan, checks each observation in sequence, matches the independent read and verifies the remaining insertions against the original list. Review `placement_continuation`, the exact remaining changes and the new build ID. No request is sent during this review. Execution still requires a new output folder, a fresh matching preflight, an approved ID and muted monitoring. Retain these evidence arguments and append each subsequent completed phase with another `--previous`. There is no automatic retry or rollback.

### Check an interrupted footswitch assignment

For an older preview ending with a single primary assignment and a separate latch command, stop if the first readback already contains both. Do not send the latch again. When all prior updates have matching readbacks, the latch was never attempted, and an independent vacant-position read confirms the exact grid, include the original settings folder in `--previous` and supply that fresh read as `--latch-check`. Retain the placement evidence if used. Rigzen must reconstruct the entire earlier review, match all changes and prove that no settings remain. This check can only return an inspection, with MIDI and save reviewed separately.

### Reconcile an interrupted Scene A bypass

If the last intent was a Scene A block bypass value and its readback could not complete, retain the original journal unchanged. Take two later, separately verified [vacant-position reads](#experimental-usb-read) while still on that unsaved grid. Use the original build arguments and list all previous phases in order, including the interrupted settings journal.

```sh
rigzen qc-build sound.yaml --before first --check second --position 47 --vacant run/after --previous routing --previous models --previous interrupted-settings --bypass-readback later --bypass-check confirmation
```

This offline review requires every earlier intent and readback, a final intent with no readback, no later attempt, and exactly the expected change to one bypass flag. Both independent reads must agree, including the unchanged directory and compatible catalog. A missing change, a second change or any other interrupted command blocks this path. A match establishes the resulting state. It cannot prove what delivered the change.

Check `bypass_continuation`, `next_original_step` and the new ID. Rigzen regenerates the remaining settings and requires the exact unattempted sequence. It cannot resend the interrupted operation. Only a separate approved execution with muted monitoring, a new output folder and a matching exclusive preflight can apply the remainder. Keep both evidence arguments and append the completed remainder with `--previous` for inspection. This recovery path cannot authorize a save or MIDI write.

### Compare stored QC ports on a completed trial

A source may keep an output on a row with no input, or use a separate input on its second populated row. The serial profile cannot establish what those ports do. The experimental `qc-ports` command isolates the stored port numbers. It never infers audio flow or promotes the resulting layout to a supported preset installation.

Use the same source and history as a completed, QC-only linked serial build on a vacant position. Both original clean observations must be of the same local reference on Scene A. Obtain a later independent vacant-position read of the finished trial. The reference and trial must already agree on the blocks, lane values, settings, scenes, assigned switch positions and empty MIDI tables. The review lists the separate names, placement codes, explicit latch choices and per-cell notify differences. No assignment or flag is sent.

```sh
rigzen qc-ports serial.yaml --before first --check second --position 47 --vacant run/after --previous routing --previous models --previous settings --trial confirmed
```

Review the trial and reference port pairs, each change, the remaining differences and the new `build_id`. The first populated row keeps its input and link output. The other populated row may change to the same input number. An empty row may retain an output with input zero. Other port numbers, extra cells or splits, MIDI, changes to a control and stale observations block the study.

- Only after approval, mute all monitoring and add `--execute --muted --build-id ID --out port-run`. The new folder holds the fresh preflight, intents and readbacks. Rigzen checks each row independently and stops on any mismatch. Keep the grid unsaved.
- After completion, obtain a separate [vacant-position read](#experimental-usb-read). Starting from the preview command, add `--verify port-run --build-id ID --independent final --observed-out observed.yaml` to check the evidence offline. This optional export records the working settings with the trial label and observed DSP layout. Review `retained_differences` and `route_status` even when every port matches. A successful comparison cannot authorize MIDI, a save or a recall.

### Rebuild stored ports from one YAML

Start from a standalone definition, either [prepared from a placement](source.md#keep-the-source-ports-on-a-working-trial) or exported by a verified port study. There is no need to load a reference preset or repeat a study. Check for a non-null `qc.stored_port_trial` in the first command below. This trial supports a QC-only definition created on CorOS 4.1.0 with the observed four row pairs, clear recompile flags, explicit supported switch modes, no splits and no MIDI. Even an active Program Change with value zero blocks it.

```sh
rigzen source capabilities observed.yaml --compact
rigzen qc-build observed.yaml --stored-ports --before first --check second --position 47 --vacant run/after
```

The two initial observations can be of an unrelated clean preset. They still protect the current selection, model catalog, name and destination. Review `stored_port_trial.via_ports` and `final_ports`. The entire intermediate linked serial layout comes from the requested sound with just its ports changed. Each phase uses the [ordinary construction checks](#build-an-unsaved-qc-grid). Keep `--stored-ports` on every preview and approved execution, including replays with `--previous`. Never reuse a journal from a different review.

After the settings match, the final phase updates the two empty rows individually, then the input of the lower populated row. Rigzen requires the entire working definition to match except the pending name. Obtain a separate observation and [inspect the result offline](install.md#stage-one-qc-preset) against the final YAML.

The reference study's `standalone_serial_stage_and_port_requests_match` field checks that this method would produce the same serial source and ordered port changes. It does not certify a second physical run. Both methods leave signal flow unresolved. A matching set of stored ports cannot establish audible routing. The ordinary installer, MIDI and save commands cannot continue this trial.

## Configure one preset-load Program Change

`qc-on-load` fills the first preset-load MIDI slot on a verified **unsaved** build. It is separate from `qc-build`. The command contacts only the QC when explicitly executed. It never triggers a live MIDI event, selects a preset, changes a scene or saves anything. Use the [H90 target archives](install.md#stage-one-qc-preset) as files.

The source must declare a single preset-load Program Change in the first slot with no bank selection. Its default scene must be A. Every H90 role must match the checked saved playlist and its own working observation. A declared manual pairing remains manual. The QC must have finished the preceding construction phases and still have an unchanged, unnamed, dirty working grid on A with all 142 MIDI entries blank. Existing messages, incomplete tables and any other outstanding setting block this operation.

Keep the original collection, target and role evidence from every build phase. Use `--previous` once per completed phase in order. Replace the example folders and program with your own. In this example the human-readable H90 playlist position is 5. With first PC 0, the wire value is 4. The argument checks the declared role. It cannot override the source channel, offset or program.

```sh
rigzen qc-on-load trial/collection.json --preset trial --before first --check second --position 47 --vacant run/after --installed-playlist final --load-working first-program --manual-working second-program --previous routing --previous models --previous settings --program 5
```

Review the destination, current working hash, `on_preset_load`, `manual_pairing`, the single change and the new `build_id`. Only after authorizing this setting, repeat that preview with `--execute --build-id REVIEWED_LOAD_ID --out load-run`. Use a fresh private folder and leave all controls untouched. The CLI verifies a fresh backup and checks the grid and directory immediately before sending one dedicated settings update. It sends the twelve preset-load entries in position order, with eleven blank entries. Neither general MIDI table is sent. Any mismatch stops the operation without retry or rollback.

To verify the run offline, append `--verify load-run --build-id REVIEWED_LOAD_ID` to the **preview** command. Review `observed_on_load`, `working_settings_match` and `midi_matches`. Use `load-run/step-001/after` with [`--inspect-working`](install.md#stage-one-qc-preset) for an independent full working comparison. If a run stops short of verified readback, inspect the actual device state before any further action. Do not resend an uncertain update.

A Windows test on a full-size QC running CorOS 4.1.0 passed. The resulting grid matched the expected bytes exactly and the directory remained unchanged. Switching away from an unsaved grid can discard it. Use the finish workflow below to save and verify recall.

## Save a finished build and verify recall

Use `qc-finish` only after a separately built, unsaved preset. Skip this command if `qc-install` already completed. Keep the original inputs and list each completed build phase in order. The title comes from the reviewed source or the installation name used throughout the build.

```sh
rigzen qc-finish trial/collection.json --preset trial --before first --check second --position 47 --vacant run/after --installed-playlist final --load-working first-program --manual-working second-program --previous routing --previous models --previous settings --program 5 --load-run load-run --via 11
```

`--program` and `--load-run` verify the paired MIDI change. Omit both for a source with no MIDI. `--via` requests both switches and read-only H90 checks. It requires a paired build and the original position as described [above](#install-and-verify-a-paired-qc-preset). Omitting `--via` saves without switching and cannot establish persistence through recall.

Review `create_count`, `selection_count`, name, destination, working fingerprint and both programs. With monitoring muted, append `--execute --save-id REVIEWED_ID --out finish` to the preview to run it once. Use `--verify finish --save-id REVIEWED_ID` on the preview for offline verification. The CLI verifies the complete history and a fresh buffer before creating the preset. The device must clear the dirty flag and supply the exact new directory title. The initial post-create working title may be empty until the first recall. Any other unexpected title or settings change stops the run. On return, **both** titles must match.

### Inspect an interrupted creation

A CREATE intent alone cannot prove delivery. If no switch was attempted, a fresh read can record the selected directory title and working title independently.

```sh
rigzen read qc --target --post-create-position 47 --out post-create
```

A diagnostic capture cannot authorize ordinary edits or selection. If the original review included the round trip, append `--recall-only finish --created post-create` to the original `qc-finish` preview to review only the remaining switches. This requires the original save journal, protected directory, a matching clean grid on A and no prior selection attempt. Check for a **new** ID, zero creates and two selections. For this separate operation append `--execute --save-id NEW_ID --out paired`. A one-use record in the original journal prevents a second attempt. Use the same recall-only preview with `--verify paired --save-id NEW_ID` for an offline check. This path cannot send a save, grid edit or direct H90 program change.

## Check a manual preset reload

Use three existing private QC capture folders in the order observed. The middle capture should show another occupied preset in the same setlist. Avoid switching away from unsaved edits to gather evidence.

```sh
rigzen qc-reload-check qc-before qc-away qc-return
```

The command checks the directory and positions, then reports working byte equality, endpoint scenes and dirty flags separately. With new captures it also checks increasing session times and the device, setlist, preset and raw directory fingerprints. A different middle preset may have the same title. A changed identity, inconsistent ordering or changed directory invalidates the comparison.

Older archives can show equal bytes but lack these identity and ordering checks. In that case `ordered_identity_matches` is false. Even identical endpoints cannot establish the cause of a reload, what happened between readings or what bytes are stored on the device. `saved_state` remains `unknown`.

## Check a proposed copy

Start with a QC [recipe and reviewed plan](recipes.md) using a capture or a private profile. Keep those inputs unchanged. This example checks a hypothetical copy into zero-based position 23 in the same setlist. Choose your own proposed name and position. The later capture folder must come from a separate observation of the original preset and scene.

```sh
rigzen plan lead.yaml --profile stage.json
rigzen qc-preflight lead.yaml --profile stage.json --plan-id REVIEWED_ID --check qc-later --destination 23 --name "Lead trial"
```

Replace `REVIEWED_ID` with the complete plan ID after reviewing the preview. With a single QC capture, use `--qc qc-before` in place of `--profile stage.json` throughout. Use a profile to include your protected positions.

Preflight reopens the inputs and requires the exact reviewed plan and a pending QC change. It checks the working bytes, selection, scene, dirty flags, private fingerprints and visible directory. It blocks missing fingerprints, combined H90 edits, protected or occupied destinations and matching names after trimming and lowercasing. A destination must have no name, key, cloud ID or read-only flag in either observation. Both records must be empty messages or contain the canonical position field, optionally followed by an explicit false read-only flag. Rigzen compares entire records and rejects unknown or duplicate fields even if they decode to default values.

The explicit false encoding was observed on a full-size QC running CorOS 4.1.0. Version 0.2.0-dev.7 recognizes it on new captures. Earlier dev.6 captures retain their original conservative blank-record lists. Rechecking an old archive cannot recover omitted directory bytes. Use two new captures to evaluate a previously unrecognized position.

Blockers appear in JSON and cause a nonzero exit. A stale plan or malformed capture stops the command with a diagnostic. The `check_id` binds the plan, later capture manifest, proposed position and name. Even an empty blocker list leaves `device_write_allowed` false. Use a separate native copy review to create a baseline. A recipe ID or preflight check ID cannot authorize that operation.

## Native copy to an empty position

**Experimental in 0.2.0-dev.8.** Only the standalone CLI can perform this persistent save. Use a full-size Quad Cortex on CorOS 4.1.0. The source must be a clean working preset in a local user setlist. There is no recipe argument. The QC saves its current working grid, including its MIDI assignments. Keep a manufacturer backup. This operation can change the selected preset and affect other MIDI devices.

### Review offline

Use two separate captures of the source in the same scene. Prefer a profile containing your protected positions and the first capture. You can also use `--qc qc-before` instead of `--profile stage.json` throughout if you do not use a profile. Position numbers start at zero. The destination must be in the same setlist. Use a distinct label with ASCII letters or digits, spaces, underscores or hyphens.

```sh
rigzen qc-copy --profile stage.json --check qc-later --destination 23 --name "Trial copy"
```

Review the source position, name, scene, working grid digest and destination. Require an empty `blockers` array. Keep the full `copy_id` separately. The ID binds the captures, profile when supplied, selected identity, grid, position and proposed label. Anyone with the files can compute a new ID. Review again if anything changes.

### Execute once

Close Cortex Control and any competing clients. Mute monitoring and leave the selection, scene and controls untouched. Choose a new private run directory. Replace `REVIEWED_ID` with the original copy ID only when ready for one persistent save.

```sh
rigzen qc-copy --profile stage.json --check qc-later --destination 23 --name "Trial copy" --execute --copy-id REVIEWED_ID --out copy-run
```

Rigzen recomputes the review before opening USB. In one exclusive session it verifies the fingerprints, pointer, scene, clean flag, working bytes, directory, vacancy and title and filename collisions. It captures the source in `before/`, checks the backup, records intent and rechecks the device after local I/O. It sends at most one File CREATE with a single position and label. It never sends a grid or an overwrite request. These are sampled checks. The protocol provides no atomic reservation against another change at the device.

Fresh reads must show the destination selected and clean, a new unique key, the requested title, the original scene and 255 untouched directory records, including the source. Working bytes must match apart from the top-level name, hash and date. The report distinguishes an observed working copy from independent verification of saved bytes. No automatic recall, edit, deletion or rollback follows.

### Check an interrupted attempt

Keep `copy.json`, `before/`, `intent.json`, `after/` and `result.json` when present. The intent marker means a save might have been sent. A missing result, error or unchanged pointer cannot establish non-delivery. **Do not send the save again.** Protect any working edits and check the selection. Leave the controls alone while gathering a fresh read-only capture if needed.

```sh
rigzen qc-copy-check copy-run --copy-id REVIEWED_ID
rigzen qc-copy-check copy-run --copy-id REVIEWED_ID --after qc-fresh
```

The first command uses the recorded after capture. The second uses a later capture from `read qc --out qc-fresh`. The comparison is offline and requires the original copy record and verified before capture. It reports success only for the expected copy. A different selection, changed source, unrelated directory changes or missing evidence require inspection. Nothing is written to the device during this check.

## Guarded QC edits

**Experimental in 0.2.0-dev.11.** Use a verified native copy on a full-size QC with CorOS 4.1.0. Rigzen sends one continuous parameter per execution. The first step starts from the clean copy. The MCP server cannot open USB.

| Family | Supported controls |
| --- | --- |
| Amp | CA John's 2C Ch1 gain, master, bass, mid, treble, presence and output. Smooth Operator volume, bass, treble and output. Headroom Hero gain, bass, middle, treble, master and output. |
| Pedal | Justa Boost volume. Tealbreaker gain, tone and level. |
| EQ | Low-High Cut filter frequencies and output. Graphic-9 filter frequencies, nine bands and output. |
| Gain | Existing scene-assigned LEVEL. |

`active_scene` applies only to the current scene. **`all_scenes` changes a static control across the preset**, including scenes you are not listening to. Static values must be uniform. Keep the original assignment. Expression assignments, switches, bypass, scene changes and live file imports are unsupported. A bypassed pedal can retain edits without changing the sound of the current scene. Support in the catalog does not establish hardware validation of every control.

### Review offline

Keep the original copy run and its full reviewed ID. Use a verified clean capture of the selected copy, preferably after checking a manual reload. In this example the active scene is B and the Gain block is at R4C7. Substitute your own address and active scene. Use separate private folders for inputs, runs and new captures.

```sh
rigzen recipe --qc baseline --block R4C7 --scene B --out level.yaml
```

Change only `value` in the single-setting recipe. Preview the edit without opening USB.

```sh
rigzen qc-edit level.yaml --qc baseline --copy copy-run --copy-id COPY_ID
```

Check the preset name, zero-based position, scene, address, dB values and grid hashes. The address is one-based for rows and columns. The wire row, column and parameter index are zero-based. Keep the full `edit_id` separately. It binds the copy, recipe plan, device and directory fingerprints, and the exact input and candidate bytes. IDs identify reviewed inputs and do not authenticate files.

### Execute once

Close other clients, mute monitoring and leave the preset, scene and controls untouched. Supply a new private folder outside any previous run. The next command can change the live output level.

```sh
rigzen qc-edit level.yaml --qc baseline --copy copy-run --copy-id COPY_ID --execute --edit-id EDIT_ID --out edit-run
```

Rigzen recomputes the review, opens an exclusive session, verifies the selection and grid, and checks a new backup on disk. After recording intent, it rechecks identity, directory, working bytes, slot, scene and dirty flag. It sends one sparse Grid UPDATE containing a single positional float. The command never sends a full grid, changes scenes, recalls a preset or saves. The QC has no atomic lock on front-panel changes.

The dirty flag can lag the send. Starting in dev.10, Rigzen checks the selection while waiting briefly for either a clean-to-dirty edit or a dirty-to-clean undo, then requires stable reads. A switch of preset or scene during polling stops verification. A verified forward result requires the expected dirty state, all 256 directory records intact and an exact byte match to the candidate, including other scenes, MIDI and unknown fields. Leave the working edit unsaved for inspection. A matched grid cannot establish sound quality or saved bytes.

### Several controls in one recipe

Draft from the original clean capture with `rigzen recipe --qc baseline --out tone.yaml`. Keep the header and only the rows you want to change. Order the rows, then edit their `value` fields. Each row must be a distinct pending change. Rigzen validates the whole recipe before it permits the first step. Keep the recipe and clean capture identical through all forward and inverse reviews.

For a three-control recipe, these commands preview the first, second and third steps respectively. Run each preview only after verifying the preceding step. Each preview is offline.

```sh
rigzen qc-edit tone.yaml --qc baseline --copy copy-run --copy-id COPY_ID
rigzen qc-edit tone.yaml --qc baseline --copy copy-run --copy-id COPY_ID --prior first
rigzen qc-edit tone.yaml --qc baseline --copy copy-run --copy-id COPY_ID --prior first --prior second
```

Before executing, check `review.control` for the step number, model, zero-based parameter index, units and scope. Check the address and expected grid hashes. To execute one step, append `--execute --edit-id STEP_ID --out RUN` to its preview command using that step's ID. Use new sibling directories named `first`, `second` and `third` for the runs in this example. A single Gain LEVEL recipe retains its earlier dB review format and IDs.

Each prior run must have its original `edit.json`, `before/` and matching `after/` capture. The current grid must match the last verified step exactly and still be dirty. A missing or reordered run, changed recipe, different scene, extra manual edit or partial result stops progression. If a step is interrupted, reconcile it before deciding how to proceed. Never keep sending the remaining rows on a mismatch.

To undo the third step, take its preview command above and append `--undo third`. Review the inverse and execute with its own ID and a fresh output folder. To undo the second, use the second preview command with `--undo second`. Finally use the first with `--undo first`. Each inverse expects the exact grid left by its forward step. Keep earlier edits unsaved throughout the sequence.

### Reconcile or undo

Keep `edit.json`, `before/`, `intent.json`, `after/` and `result.json` when present. **Do not resend after an interruption.** An intent file means delivery is possible. Check the existing after capture offline, or obtain a fresh read-only capture without switching or discarding working edits.

```sh
rigzen qc-edit-check edit-run --edit-id EDIT_ID
rigzen read qc --out fresh
rigzen qc-edit-check edit-run --edit-id EDIT_ID --after fresh
```

To preview an inverse offline, use the original recipe, clean baseline and copy ID. Use `--undo-after fresh` for an independently verified later observation or omit that option to use the run's `after/` folder.

```sh
rigzen qc-edit level.yaml --qc baseline --copy copy-run --copy-id COPY_ID --undo edit-run --undo-after fresh
```

Only after reviewing the reversed values, original grid hash and new ID, append `--execute --edit-id INVERSE_ID --out inverse-run` to that preview command to send the one original float. The same live precautions apply. The inverse requires the exact dirty edited grid on the same copy and scene. Any other working change blocks it. The QC can still report dirty after the original bytes return. No automatic undo or dirty-flag reset occurs.

On Windows, the first live inverse returned the original working bytes with the dirty flag clear. Immediate verification stopped on a state change, so a separate read-only capture established the result. With the revised polling, a later Windows test undid three edits in reverse order. Each immediate read matched the preceding working grid. The dirty flag stayed set for the first two steps and cleared after the last. A separate read confirmed the exact original working bytes, all bypass and MIDI data, and the unchanged directory. No save or recall was sent. This verifies working-grid recovery on the tested setup. Independent saved-file bytes remain unknown.

## Experimental USB read

The Windows reader has been tested on a full-size Quad Cortex running CorOS 4.1.0. A separate Windows session read back an unsaved Gain change with matching working bytes. Hardware checks on macOS and other firmware versions remain open.

Close Cortex Control and other QC clients. Connect one full-size QC. Start on an occupied local user preset. Keep the selection, scene and controls unchanged while reading. Avoid changing presets to prepare for a test if that would discard working edits.

```sh
rigzen devices
rigzen read qc
```

The first command counts candidate HID interfaces and MIDI endpoints. The second opens one QC interface exclusively, begins a session and prints a JSON report. To write a private capture instead of repeating the live read, use the following form for that second command. Choose a new directory under an existing private parent.

```sh
rigzen read qc --out ../private/qc-check
rigzen verify ../private/qc-check
rigzen inspect --qc ../private/qc-check/working.pb
```

The capture includes `working.pb`, `report.json` and `manifest.json`. The working grid can include unsaved edits and private metadata. The report includes the current user setlist name, 256 directory records with preset names and the active zero-based position. Directory keys, serial numbers and cloud IDs are omitted from that summary. A successful archive verification checks local files only. These files do not restore a device.

An optional [target capture](install.md#target-reads) with `--target --out NEW_FOLDER` retains the raw selected setlist and model repository payload from those same reads. These files can contain private identifiers. The [QC installation plan](install.md#stage-one-qc-preset) can compare two such archives for native filename collisions and catalog changes. The plan reports byte equality separately from the comparison of the extracted model definitions. Even matching definitions leave licenses and asset availability unverified. A setlist listing cannot supply the saved preset bytes.

A separate diagnostic, `rigzen read qc --target --vacant-position 47 --out start`, reads the **already selected** position only. It requires explicit hardware authorization, prior review of the blank record, and a separately authorized selection. The position is zero-based. This read command never moves the selection. It checks the pointer, blank record, directory, working bytes and session stability. The `qc_vacant` archive distinguishes an empty directory entry from the current buffer, which may have unsaved edits. It cannot serve as a saved selection for copy or edit commands. Use the [offline QC plan](install.md#stage-one-qc-preset) to check a starting grid or inspect subsequent work. An untouched position on Windows returned an explicitly empty name. Rigzen retains the original bytes and uses a temporary title only to decode this working state offline.

### Private capture fingerprints

Starting with 0.2.0-dev.6, new QC archives include `session.binding` in their private `report.json`. It records the host session start time in microseconds, SHA-256 fingerprints of the serial, setlist key, selected preset key and exact directory bytes, and positions with blank directory records. The serial and keys themselves are omitted from the report. Keep the hashes private too. They can link captures of the same rig. The ordinary console report and MCP responses omit this binding.

Starting with dev.8 the private binding also includes a digest per directory record for copy verification. Each separate session produces a new capture manifest even if the grid is unchanged. Use the working bytes to check for a grid change. The fingerprints depend on identifiers reported by the device. The host clock can be wrong and the files are unsigned. Comparing captures cannot establish current device state.

### What the session does

- Filter by USB vendor `152a`, product `880a` and interface 5. Windows also requires the `MI_05` token on the enumerated HID path. Collapse duplicate usage entries for the same HID path. Never choose between distinct matching paths by enumeration order. Discovery may omit a busy device.
- Request exclusive I/O using overlapped Windows access with sharing disabled or macOS HID exclusive mode. Stop if the first 1.5 seconds contain input from a previous or competing session.
- Start the heartbeat and read the device version. Require the expected model, firmware and serial evidence. Announce compatibility and require a positive reply matching the announcement ID before connecting.
- Read the model catalog once to start the state stream. On the tested unit, omitting this step left the position query unanswered. The reader checks for a nonempty catalog payload and discards it. Verify identity again after startup and before exit.
- Read the current pointer, scene and dirty flag around two matching working-preset reads and two matching directory reads. The wire command named `RecallPreset` uses only the READ action, without a destination. The read command does not select a preset, switch scenes, edit parameters, save or reset communication buffers.
- Require matching request IDs on every position, scene, dirty flag, directory and working preset read. CorOS 4.1.0 answers the firmware identity and catalog queries with untagged UPDATE messages. Rigzen accepts untagged responses only for those two queries. Ignore bare READ acknowledgements. Refuse unsupported folders, incomplete directories, ambiguous indices, a duplicated selected key or mismatching working and directory names.
- End an established session when the transport is still healthy, then release the handle. No automatic reopen or request resends.

A clean dirty flag and matching directory reads still do not establish byte equality with a saved file. Directory and working-preset observations are sampled separately.

### Input buffering

A dedicated I/O loop continuously drains reports while the protocol thread checks directory and preset messages. Overflow of the bounded 8,192-report queue discards the entire snapshot. On Windows, the same pending overlapped read survives heartbeat timeouts and remains active during writes. Windows reports must contain exactly 129 bytes.

On macOS, one owner serializes reads with synchronous HID writes. The native HID callback continues buffering during a write. Short callbacks are padded only when the device report ID, header and entire declared payload are present. Rigzen cannot detect every fragment dropped by an OS driver or by HIDAPI before it reaches the application queue.

### If a read fails

A timeout can mean incompatible firmware, a stale session, missing fragments, or an unverified handshake requirement. Windows write error 31 and the corresponding macOS status `0xe0005000` have uncertain delivery. A query still needs its own matching reply. Other I/O failures stop the read. Do not assume a timeout implies any preset change.

Before reporting an issue, record the host OS, QC model, firmware and failing stage. Keep preset data, device identifiers, paths and raw captures private.

Rigzen implements a limited QC protocol in Rust. Its tests replay synthetic reports, including stale replies, disconnections, changing selections, directory conflicts and malformed captures.
