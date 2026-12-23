# Rigzen

Describe a sound to an AI assistant. Rigzen gives it a catalog of Quad Cortex models and controls, validates a standalone YAML or JSON definition and turns revisions into targeted changes on one working grid. Keep the definition in your private sound library. The QC workflow needs no H90, device export or preset-specific code.

**Development preview.** [Create a sound and iterate](docs/source.md#create-and-iterate-on-a-qc-tone) with the development executable. On a full-size QC running CorOS 4.1.0, all 599 grid models passed connected placement and a setting or bypass change. A separate tone with a capture, dual IR and plate reverb passed [save and recall](docs/qc-catalog.md#connected-coverage-on-coros-410). Listening comparisons are still pending. See the [feature overview](docs/roadmap.md#what-works-today) for the scope of the development branch and public prerelease.

In the same QC session, you can [name and copy scenes](docs/qc-scenes.md), [add, move, replace or remove a block](docs/qc-chain.md), [change a switch or delay subdivision](docs/qc-catalog.md#test-switches-and-dependent-controls) and [choose cabinet microphones](docs/qc-catalog.md#verify-a-cabinet-menu). Check the model and operation against the trial evidence for your QC. A connected drive and delay test verified the scene settings and a separate save and recall.

On the QC, both a [parallel amp tone and a tone with two independent splits](docs/qc-routing.md#save-and-recall-the-parallel-tone) passed save and recall checks. You can [reopen a saved catalog tone](docs/qc-reopen.md), adjust the selected preset and save a variation in a vacant position. Rigzen checks the original and recalls the variation.

Use the [offline inventory](docs/inventory.md) to check an individual model, control, scene or save path before asking for an edit. It builds a searchable local report from the catalog and private trial folders.

[Compare live QC meter readings](docs/qc-meters.md) while playing the same riff through two sounds. Rigzen checks the input peaks and compares the grid, output and headphone levels without recording audio or changing the rig.

For the H90, [build a program from a private library](docs/h90-native.md). Rigzen saved and recalled all 75 algorithms across 38 series and parallel programs. Saving to a confirmed INIT position and recalling that save each require a separate review. If the list is full, [review an inactive position for initialization](docs/h90.md#initialize-an-inactive-h90-slot).

After recall, [refine the working sound](docs/h90-native.md#refine-a-recalled-sound) through the CLI or an attached MCP session. [Live checks](docs/h90-native.md#working-control-results) covered all 75 algorithms, including an effect-specific knob on 74 and gain and bypass on Mute. Check which controls are available on each side, adjust several together, preserve manual edits and keep the accepted settings in one private YAML file. Live changes leave the saved program untouched.

To keep an audition, [save the accepted H90 definition](docs/h90-live-save.md) to a verified free slot and recall it with separate approval. Windows tests covered all 75 algorithms. The [save and recall results](docs/h90-live-save.md#broader-live-save-trials) distinguish exact matches from two working differences.

For a paired rig, [map QC scenes to saved H90 programs](docs/scene-map.md). Rigzen can select both from the computer, verify each device and skip selections that already match. Neither device needs a permanent MIDI configuration change.

## Create a sound without a device

Use [one private sound library](docs/source.md#keep-a-sound-in-a-private-library) for QC and H90 conversations. Start `rigzen sound --library sounds --mcp --allow-library-write` with an existing private folder. The assistant can simulate changes, show a separate save preview and reopen the accepted definition by key in a later session. Omit `--allow-library-write` for read-only library access. This workflow stays offline.

Build the development branch with `cargo build --locked --release` and put `target/release/rigzen` or `target\release\rigzen.exe` on your PATH. Try asking for a warm clean sound with a short plate and a final level control.

```sh
rigzen tone models
rigzen tone models 1139
rigzen tone example --out sound.yaml
rigzen tone check sound.yaml
rigzen tone apply sound.yaml --simulate --session rehearsal
```

Ask for more drive, edit `GAIN` in the same file, then run the last command again. Rigzen shows the previous and requested values. An unchanged file produces zero writes. To [add an effect in place](docs/source.md#add-an-effect-in-place), put it in an empty cell in that same file. The definition also supports [parallel paths](docs/source.md#mix-two-parallel-paths) with independent branch levels and pan. Use `rigzen tone mcp` for an offline AI session with no startup preset. [Editing an authorized QC session and saving](docs/source.md#work-on-one-authorized-qc-grid) are separate decisions.

When you want to keep that revision, [resolve the complete QC sound](docs/source.md#keep-an-accepted-qc-sound) with `rigzen tone resolve`. Put the resulting YAML in your private versioned library. Use `rigzen tone rehearse` to check that a fresh simulation can rebuild it from the file alone. Both operations run offline. Saving on the QC remains a separate decision.

Use [`tone adjust --changes`](docs/source.md#make-conversational-changes) to propose several controls in one revision. In a rehearsal, [`tone simulate-turn`](docs/source.md#rehearse-a-manual-adjustment) lets you try a player's manual change before asking the assistant for a revision. Review `manual_revision.yaml` in session status to keep those adjustments with zero setting requests.

For a wider choice of amps, cabs and effects, start `rigzen tone mcp --catalog private/catalog.json` with a [private QC catalog](docs/qc-catalog.md#create-a-catalog-draft). The full-size 4.1.0 observation covers 599 grid models. [Check the catalog offline](docs/qc-catalog.md#check-the-full-catalog-offline) or [edit a connected catalog tone](docs/qc-catalog.md#edit-a-connected-catalog-tone), including [linked rows and parallel paths](docs/qc-routing.md) on Windows with matching model evidence. Saving and recalling a tone need separate approval.

For the H90, use `rigzen tone models --h90` to discover controls and `rigzen tone check program.yaml` to compile a [standalone H90 definition](docs/h90.md#author-a-new-h90-program). The standalone layouts cover Room with Thru, Spring with Thru and Rotary with Spring. [Incremental editing](docs/h90.md#refine-the-selected-h90-program) covers selected knobs on both sides. Rigzen checks the whole revision and verifies each change before sending the next. Verified working edits on the pedal cover Room A Mix at 14% and 15% and a separate [Hall A Mod Level trial](docs/h90-native.md#try-a-reversible-hall-edit) at 25 and 50. You can [rehearse H90 revisions offline](docs/h90.md#try-revisions-without-a-pedal) using `--simulate`. Creating a program or [keeping an accepted working edit](docs/h90.md#keep-an-accepted-working-change) requires separate, explicit approval.

To version a supported H90 sound, [resolve the complete program](docs/h90.md#keep-an-independent-h90-program) with `rigzen tone h90-resolve`. Use `rigzen tone h90-rehearse` to rebuild it offline on a simulated replacement without the original library or session. Physical installation and listening still require separate verification.

## Existing presets and paired rigs

Start a private variation from a [selected QC preset](docs/qc-adoption.md) or an [archived H90 program](docs/h90-native.md#make-a-variation-from-a-saved-h90-program). Both workflows protect the original and keep the decision to save separate.

On Windows, Rigzen has built, saved and recalled a supported dual-amp preset on a full-size Quad Cortex running CorOS 4.1.0 and verified the resulting H90 selection. Separate unsaved single-row trials verified a stereo cab and latching footswitch, then a different amp, mono cab, graphic EQ and VCA compressor. It has [created, recalled and checked H90 programs](docs/h90.md#reviewed-effect-layouts) in three series layouts on firmware 1.13.3.91. The [model registries](docs/install.md#extending-model-support) describe which settings each operation supports.

To create both H90 programs and the preset together, [survey the original collection and targets](docs/install.md#survey-possible-destinations) and [prepare one private installation session](docs/install.md#review-one-complete-installation) with `rig-prepare`. Reopen, inspect and verify it offline with `rig-install`. A Windows trial verified both H90 saves and the [QC installation](docs/qc-usb.md#install-and-verify-a-paired-qc-preset), including the automatic and manual pairings. The combined installer stopped during its first direct H90 recall. The remaining steps were verified separately. An uninterrupted `rig-install` run and macOS hardware verification remain open.

To [build and check an unsaved trial](docs/qc-usb.md#run-an-unsaved-trial), preview `qc-trial` from two clean observations. One approved run can select a blank, build from the actual inserted defaults and leave the result on Scene A. The separate operating phases have Windows readbacks. The combined run still needs hardware validation.

For smaller tasks, [switch presets](docs/qc-usb.md#guarded-preset-selection), [copy to a blank position](docs/qc-usb.md#native-copy-to-an-empty-position), [edit or undo controls](docs/qc-usb.md#guarded-qc-edits) or [build an unsaved preset](docs/qc-usb.md#build-an-unsaved-qc-grid). For unsupported source settings, [test model placement separately](docs/qc-usb.md#test-model-placement-separately). Leaving an unnamed dirty trial without a save requires a separate [discard review](docs/qc-usb.md#discard-an-unnamed-trial). Rigzen is an independent project unaffiliated with Neural DSP and Eventide.

## Try it without a device

Download a standalone archive from [GitHub Releases](https://github.com/zendril/rigzen/releases) and follow the [verification and setup guide](docs/build.md). The same executable includes the command line and MCP server. From a checkout with stable Rust, run `cargo build --locked --release` and use `target/release/rigzen` or `target\release\rigzen.exe`. The examples below assume the executable is on your PATH.

```sh
rigzen summary --demo
rigzen compare A B --demo
rigzen recipe --demo --block R1C1 --scene B --out lead.yaml
rigzen plan lead.yaml --demo
```

The synthetic preset has a single Gain block. A fresh recipe should show one unchanged setting. Change only `value` in the file to `3.0`, then repeat the last command to preview the new dB setting. No device or account is required.

### Try a complete rig offline

With the development build, generate a [four-file example](docs/install.md#try-the-synthetic-collection) in a new folder. It contains one dual-amp QC preset with eight scenes and two H90 programs. All settings are synthetic.

```sh
rigzen source example --out sample
rigzen source install rehearse sample/collection.json --collection --out rehearsal
rigzen source install rehearse sample/collection.json --collection --verify rehearsal
rigzen source mcp-config sample/collection.json --preset split
```

The rehearsal starts with empty simulated stores. Program Change 0 selects slot 1 on preset load. Scene F keeps slot 1 until the simulated manual selection of slot 12. The last command prints a read-only AI client configuration. These commands never open a device.

To edit the [complete rig in YAML](docs/source.md#author-a-complete-rig-in-yaml), run `rigzen source yaml --example --out demo.yaml`. Review the controls and assignments, then run `rigzen source check demo.yaml` and `rigzen source install readiness demo.yaml`. An assistant can inspect the same document in a read-only `source mcp` session.

## Compare patch and loop levels

Development builds can [send one DI through several manually selected sounds](docs/audio.md) and compare stereo loudness, peak headroom, dynamics and tone. Try `rigzen audio demo --out level-demo` offline and open `level-demo/rigzen-levels.html`. The demo uses only synthetic audio and plays nothing.

For automatic selection on Windows, [inspect the QC and preview a sweep](docs/sweep.md). Review the exact setlists, slots, scenes and reference. A rehearsal exercises temporary routing and restoration without opening ASIO. A measurement uses the same signal on every pass, closes the stream between passes and checks the return to the starting state. Both live modes require explicit confirmation. Physical mutes stay in place.

`audio measure` previews by default. Windows ASIO playback is experimental and requires `--execute` and a separate confirmation per pass. **Isolate speakers and headphones first.** Route USB Input 5 through the grid to USB Output 7/8 only. Rigzen never changes a mute or applies the suggested trims. On any platform, use `audio prepare` and `audio import` with externally recorded WAVs.

## Plan from verified captures

**New in 0.2 development builds.** Open existing capture folders directly or keep their paths and MIDI settings in a [private rig profile](docs/profiles.md). The example uses a QC working capture and a full H90 playlist. Choose your own slot, MIDI channel and program offset.

```sh
rigzen summary --qc qc-main --h90 h90-list --slot 6
rigzen profile --qc qc-main --h90 h90-list --slot 6 --channel 4 --first-pc 0 --out stage.json
rigzen links --profile stage.json
rigzen mcp-config --profile stage.json
```

Repeat `--qc` for other captures or add `--reference-qc earlier.pb` to check an older binary export for shared programs. `summary --profile stage.json` includes the [H90 working and saved control comparison](docs/h90.md#compare-working-and-saved-controls) when both inputs are present. Capture-bound recipes carry the verified input fingerprint. Keep the profile and captures private. These commands are offline. The v0.1.0 download supports loose files and capture creation.

## Look up supported controls

Run `rigzen profiles status` to see the active [QC and H90 device profiles](docs/device-profiles.md). Export, validate, install or roll back support data offline. Preview firmware changes and tone migrations before switching profiles. A running CLI or MCP session keeps its original selection.

[Discover QC controls by firmware](docs/qc-catalog.md) from a private target archive. `rigzen qc-catalog import --capture qc-target --out private/catalog.json` creates a reusable snapshot. Search it with `rigzen qc-catalog show private/catalog.json --search Plate`, compare releases with `qc-catalog diff`, or start `rigzen tone mcp --catalog private/catalog.json`. Ask the assistant to find a model with `tone_catalog` and check its supported settings with `tone_models`. Catalog entries include unreviewed models. Licenses and installed assets remain unknown.

Use `rigzen source capabilities rig.yaml --compact` or `rigzen source capabilities collection.json --collection --compact` to [see exactly which controls can be edited and built](docs/install.md#check-the-controls-in-one-sound). Omit `--compact` for control-level details and previous operation readbacks.

To create a new sound from one or more existing definitions, [combine QC and H90 sources](docs/source.md#combine-standalone-members), [reuse QC blocks](docs/source.md#reuse-blocks-from-a-collection), [extract one scene](docs/source.md#extract-a-single-qc-scene), [adapt to another QC placement](docs/source.md#adapt-a-qc-source-to-another-placement) or [apply a short variation](docs/source.md#make-a-variation). Review the diff before creating the new standalone YAML. [Add it to a collection](docs/source.md#add-a-variation-to-the-library) with identical programs shared or revised programs on distinct logical slots. Read-only MCP can preview variations on an already assembled source.

For a library, run [`rigzen source capabilities collection.json --collection --summary`](docs/install.md#find-missing-support-across-a-collection). It shows which presets share each program, the QC blocks and switches that need attention and the presets that passed the source checks.

Use [`rigzen models`](docs/install.md#look-up-models-and-controls) to see the model inventory without connecting either device. For example, `rigzen models --qc 46` shows parameter order, units, choices and edit limits. `rigzen models --h90 Spring` shows the supported side combinations and assignments. Use `--capture` with a target archive to check the QC declarations or [check which saved H90 layouts rebuild](docs/install.md#check-saved-h90-programs-against-the-registry). To see which active pedal observations are still needed across a collection, [check existing H90 references](docs/install.md#check-existing-h90-references).

To [rehearse settings across complete layouts](docs/install.md#rehearse-a-whole-placement), run `rigzen source compare-defaults collection.json --collection --defaults placement.yaml --rehearse`. Repeat `--defaults` for each placement. This shows when the model list is complete but there is no matching grid. Check `windows_readbacks` for the exact model operations still missing Windows evidence. `placement_differences` explains mismatched routing or flags on otherwise matching grids.

## Document a QC sound

Use `rigzen h90-patch --h90 program.pgm90` to review [saved routing and assignments](docs/h90.md#saved-routing-and-assignments). Plans show H90 coverage separately from changes to the selected controls.

Use `rigzen qc-patch --qc baseline --out patch.json` for a [read-only report](docs/recipes.md#read-only-qc-patch) including switches, mic selectors, bypass, stomp mappings, scene labels and colors, routing and MIDI. Plans show [grid and lane coverage](docs/recipes.md#coverage-by-position) separately. Add `--scene B` for one scene. The report identifies gaps in schema 1 recipes and cannot be applied to hardware.

## Rebuild from a private collection

With development builds from `0.2.0-dev.14`, [draft a standalone source](docs/source.md) for a QC preset, an H90 program or a pair of programs linked to a preset. Rebuild offline with only the executable and your standalone JSON or YAML file.

```sh
rigzen source check rig.json
rigzen source build rig.json --out review
rigzen source verify rig.json --built review
```

Use [a source recipe or a read-only MCP session](docs/source.md#review-tone-changes) to plan a revision. [Compare independent observations](docs/source.md#compare-independent-observations) to check both saved programs and the QC grid against the same source.

To share one preset with all of its H90 dependencies, [isolate a source-only collection](docs/source.md#isolate-a-single-preset) with `rigzen source isolate collection.json --preset lead --out portable`.

When several presets share one H90 program, [keep a single definition per sound](docs/source.md#share-programs-across-a-collection). An index declares the preset-load and manual pairings. Check every dependency and rebuild the set in one pass.

```sh
rigzen source collection collection.json --build review-all
rigzen source collection collection.json --verify review-all
rigzen source mcp-config collection.json --preset main
```

[Review changes across the collection](docs/source.md#review-edits-across-a-collection) and see every affected preset before writing a revision. Separate proposals cover QC [scene](docs/source.md#change-an-assigned-qc-switch-or-bypass) and [shared](docs/source.md#change-a-shared-qc-switch-or-bypass) switches and bypass, [H90 routing and assignments](docs/source.md#review-h90-routing-and-assignments), and [logical program moves](docs/source.md#move-a-logical-h90-slot). Use [`source diff`](docs/source.md#compare-two-source-revisions) to see which settings, mappings and output files changed.

Run `rigzen profiles recovery collection.json --collection` to [review the whole library offline](docs/device-profiles.md#review-recovery-dependencies). Check required models, assets and assignments, then compare proposed firmware profiles without changing any definition. For one sound, use `rigzen profiles recovery rig.yaml`.

To [plan a managed rig](docs/install.md#plan-a-managed-rig), version the desired QC setlists, H90 slots and shared MIDI relationships in `rig.yaml`. Run `rigzen profiles deployment rig.yaml --simulate-empty` for a placement rehearsal or supply private target archives to compare existing positions. Planning stays offline and grants no permission to replace a sound.

Use `rigzen inventory --deployment rig.yaml` to [check which sounds rebuild](docs/inventory.md#check-the-sounds-in-a-deployment). Filter the results by logical key or by stage, including simulated reopening and physical replacement verification.

Check [configuration coverage](docs/install.md#check-configuration-coverage) with `rigzen profiles coverage rig.yaml`. See which settings Rigzen can reconstruct, which depend on archived evidence and which need manual setup. Keep expected device-wide settings alongside the sound references in your private layout.

Run `rigzen profiles acceptance rig.yaml` to [test a recovery checkout](docs/install.md#test-a-recovery-checkout). It simulates replacing either unit and the whole rig, checks interruptions and requires zero writes on repeat. An optional `--audio-session` adds measurements from existing recordings.

Use [the restore rehearsal](docs/install.md#rehearse-a-restore-and-resume-it) to rebuild either simulated device or both from the layout. Interrupt a save, reopen the private journal and verify that a resume preserves matching sounds. Physical recovery still requires separate device evidence.

Use a [firmware review and installation rehearsal](docs/install.md) to check the complete collection from its index and declared source files alone.

```sh
rigzen source compatibility collection.json --collection --require-supported
rigzen source install readiness collection.json --collection
rigzen source install rehearse collection.json --collection --out rehearsal
rigzen source install rehearse collection.json --collection --verify rehearsal
```

The rehearsal builds a blank QC grid, simulates H90 imports, saves and recalls in memory, and checks both program roles. Use the [paired plan](docs/install.md#rehearse-against-inventories) to repeat this on copies of actual inventories. Use [QC checkpoints](docs/install.md#inspect-a-qc-working-grid-offline) to see which settings a sparse edit could reproduce on an observed layout and which would remain different. Keep all generated files private. [Review both H90 programs together](docs/install.md#review-two-h90-programs-together) and [audit a complete trial](docs/install.md#audit-a-complete-rig) from private journals. A clean-target demonstration remains [open acceptance work](docs/roadmap.md#acceptance-test-for-rebuilding-a-complete-rig).

## Try edits on local copies

In 0.2.0-dev.5 and later development builds, [stage a reviewed plan](docs/recipes.md#stage-and-recover-local-files) for the QC, H90 or both. Rigzen backs up the exact input bytes for each changed device and checks the proposed files before reporting success. Recovery copies those originals to a fresh folder. Keep the plan ID separately and keep the files private.

## Work with exports

```sh
rigzen summary --qc before.pb --h90 program.pgm90
rigzen inspect --qc before.pb
rigzen compare A H --qc before.pb
rigzen diff qc before.pb after.pb
rigzen links --qc one.pb --qc two.json --sysex playlist.syx --channel 7 --first-pc 0
```

| Input | What Rigzen reads |
| --- | --- |
| [`--qc`](docs/qc.md) | Full-size CorOS 4.1 raw BinaryPreset or decoded diagnostic JSON. Includes scene controls, grid bypass, routing fields, model IDs, selected display conversions and MIDI tables. |
| [`--h90`](docs/h90.md) | A native `.pgm90` file. Shows side labels and embedded algorithm settings. |
| [`--sysex`](docs/h90.md) | Recorded H90 replies. Distinguishes playlist, working state and saved programs. Use `rigzen extract --sysex saved.syx --out copy.pgm90` for one saved reply. |
| [`--hid`](docs/qc-usb.md) | Recorded QC HID reports. Shows frame counts, commands and lengths. |
| [`--audio`](docs/audio.md) | A private reamp session or full sweep folder for `inspect`, `summary` or MCP. Rechecks WAVs, routing evidence when available and measured levels offline. |

`summary` gives a compact inventory. `inspect` returns the decoded data. `compare` checks two scenes of one preset. `diff qc|h90|sysex|hid BEFORE AFTER` compares two files of one kind and reports SHA-256 hashes and changed JSON paths. `inputs_equal` compares bytes. `projection_equal` compares the fields Rigzen decodes. Unknown metadata, identifiers and native encodings can change without appearing in the field list.

`links` groups possible references by H90 program identity across the supplied QC snapshots. Supply your actual MIDI channel and the raw PC number that selects slot 1. Check unresolved messages and custom maps before drawing conclusions. An active preset may contain unsaved edits. Two files alone cannot prove a live connection or a successful recall.

The [recipe guide](docs/recipes.md) covers three-way previews and creating new H90 Room, Spring or Rotary + Spring program files. Output is JSON except for source and recipe YAML, optional TOML configuration, help and MCP traffic. Diagnostics go to stderr. WAVs are limited to 25 MiB each. Other files have a 4 MiB limit, with smaller limits for specific formats.

## Use an AI assistant

For new sounds, launch [`rigzen tone mcp`](docs/source.md#use-a-tone-assistant) over stdio. The following instructions configure the existing read-only analysis server for captures, sources and demo inputs.

Run Rigzen from its permanent location and generate the settings for a local stdio server. Use the first command for clients with a JSON `mcpServers` section or the second for a TOML `mcp_servers` table.

```sh
rigzen mcp-config --demo
rigzen mcp-config --format toml --demo
```

Review the result and merge the Rigzen entry into your client's settings. The command validates the inputs, resolves absolute paths and prints the configuration. It leaves existing settings alone. Keep this output private because it includes local paths.

For personal material, replace `--demo` with one or more input flags above and absolute file paths as separate arguments. Restart the server to refresh them. Only give your AI client data you are willing to share with that client and its provider.

| Tool | How to use it |
| --- | --- |
| `inspect_rig` | Start with `compact: true` to find scenes, block addresses and effects. For a source session add `rehearse_installation: true` for the [offline simulation](docs/install.md#start-with-the-collection-alone). |
| `compare_scenes` | Supply `from` and `to` as letters A–H. Reports changes missing from continuous recipes. |
| `plan_qc_recall` | Preview MIDI bytes for a numeric setlist, bank, slot and optional scene and channel. This tool never sends MIDI. |
| `draft_h90_patch` | Read-only saved H90 settings, routing and assignment evidence. Use `{}`. |
| `draft_qc_patch` | Read-only QC patch with coverage and gaps. Optional `scene` A–H. |
| `inspect_links` | Use an empty argument object with a profile. Otherwise supply `channel` and `first_pc` with a QC snapshot and H90 playlist. |
| `draft_recipe` | Optionally select an exact `block` or a QC `scene`. Returns editable YAML. |
| `plan_changes` | Supply the YAML as a `recipe` string. Review differences, conflicts, staging blockers and file hashes. |

Try asking “Compare A and B. Draft a change to the final Gain on B only, targeting 3 dB. Show the existing setting and preview the recipe.” The MCP tools work on the startup snapshot. They cannot choose file paths, save files, run shell commands or contact a device.

## Experimental live inspection

**Hardware access requires [explicit `tone` device mode](docs/source.md#work-on-one-authorized-qc-grid), `devices`, `read`, `qc-catalog capture`, `qc-catalog preflight`, `qc-catalog verify --execute`, `monitor`, `audio measure --execute`, `rig-survey --read`, `rig-install --execute`, `qc-select --execute`, `qc-discard --execute`, `qc-build --execute`, `qc-trial --execute`, `qc-study --execute`, `qc-ports --execute`, `qc-on-load --execute`, `qc-finish --execute`, `qc-install --execute`, `qc-copy --execute`, `qc-edit --execute`, `h90-init --execute`, `h90-create --execute`, `h90-library --device`, `h90-library-create --execute`, `h90-library-edit --execute`, `h90-select --execute`, `h90-install --execute` or `rig-observe --observe`.** Close vendor editors and other clients first. Keep the selection and controls unchanged during a read. See the [QC requirements](docs/qc-usb.md) and [H90 protocol notes](docs/h90.md). The QC reader targets one full-size QC on CorOS 4.1.0. The H90 reader requires one input and one output named `H90 Pedal`.

```sh
rigzen devices
rigzen read qc --out qc-capture
rigzen read h90 --out h90-capture
rigzen read h90 --playlist --out h90-playlist
rigzen verify h90-playlist
```

Omit `--out` to print the working report without an archive. Each archive requires a new folder under an existing parent. It includes `report.json` and either `working.pb` or `snapshot.syx`. The optional H90 playlist export also requests the 99 saved positions by program ID. Rigzen rereads the files and writes `manifest.json` last. `verify` checks expected filenames, hashes, report consistency and saved identities offline. Discard incomplete captures. Hashes do not prove authenticity, saved state, or restore compatibility.

Keep raw files, reports and backups private. Use separate version control for your own recipes. Retain manufacturer backups.

## Check a QC reload or proposed destination

In 0.2.0-dev.6 development builds, [compare three working captures](docs/qc-usb.md#check-a-manual-preset-reload) from a manual preset round trip. Use [QC preflight](docs/qc-usb.md#check-a-proposed-copy) with a reviewed plan and another capture to check for changes, protected destinations and name collisions. Both commands run offline. Neither establishes saved preset bytes or enables device writes.

## Native QC copy

**Experimental in 0.2.0-dev.8.** [Review a native copy](docs/qc-usb.md#native-copy-to-an-empty-position) with two verified captures. The standalone CLI previews by default. Execution requires the reviewed copy ID, a new backup directory and an explicit flag. It can permanently create a preset and select it, including any associated MIDI behavior. The command saves the clean working grid as observed. It cannot install a staged file. The read-only analysis server has no hardware access.

## Try unsaved QC changes

For a complete source on a verified blank, follow the [working build instructions](docs/qc-usb.md#build-an-unsaved-qc-grid). A separate [stored port trial](docs/qc-usb.md#rebuild-stored-ports-from-one-yaml) can reproduce one additional port layout from YAML. This trial always stays unsaved.

**Experimental in 0.2.0-dev.11.** [Review one control at a time](docs/qc-usb.md#guarded-qc-edits) on a verified native copy. Scene-assigned controls affect the active scene. Static controls affect every scene. Each command requires a separate edit ID and backup directory to send anything. To continue a recipe, supply each earlier verified run with `--prior`. Rigzen checks the entire working grid, leaves changes unsaved and never retries automatically. Undo steps individually in reverse order.

## Check a manual scene change

With 0.2 development builds, compare two pairs of working captures offline. The optional [MIDI monitor](docs/profiles.md#check-a-manual-scene-change) records program and control changes from one explicitly selected input on Windows or macOS.

```sh
rigzen summary --before-qc qc-before --before-h90 h90-before --qc qc-after --h90 h90-after
```

Read `captures.scene_check` for the two scenes, working H90 positions and whether the program identity changed. Two matching endpoints cannot rule out an intervening recall.

## Development

[rigzen-core](https://github.com/zendril/rigzen/tree/main/crates/rigzen-core/src) owns the codecs, comparison and planning logic. [rigzen](https://github.com/zendril/rigzen/tree/main/crates/rigzen/src) supplies CLI, MCP, local file handling and OS transports. See the [roadmap](docs/roadmap.md) for remaining checks.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Tests use synthetic inputs. They never open USB, MIDI or audio devices.
