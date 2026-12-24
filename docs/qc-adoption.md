# Make a separate variation of an existing Quad Cortex preset

Use `rigzen tone adopt` to start from a named QC preset without an earlier
Rigzen save journal. The original preset remains the selected working
sound during editing. A separate save step can create a new variation in
a different vacant position. Keep the editing session private.

## Start with two observations

On a Windows host with exclusive QC access, select the existing local
preset on scene A and confirm that it has no pending edits. Specify its
zero-based position. The read command never selects a preset or changes
its settings.

```text
rigzen tone adopt --catalog qc.json --evidence trial --position 7 --device --session visit
```

Use a new directory for `visit`. Repeat `--evidence` for additional model
trials. Include `--library assets.json` for capture or IR blocks. Supply the
same catalog, library and trials on later commands. Use
`--xlr-disconnected` and `--headphones-off` only when those declarations
are true.

For offline inspection of two matching, independently timed private QC
observations, replace `--device --session visit` with
`--before first --check second`. Use two full target archives or two
named-grid observations. If a Program Change is present, optionally add
`--paired-h90 h90-target` to check the mapped slot against a private
H90 target before editing. Inspection cannot open an editing session,
confirm wiring or approve a save.
Neither path establishes a save or recall. Check
`source_recall_verified: false`, `saved: false` and `device_writes: 0`.

## Revise the working sound

Copy `visit/tone.yaml` to a separate file such as `variation.yaml`. Keep
the original file and the rest of the journal intact. The YAML describes
editable controls. The session retains native values outside that scope.
Keep this session for further protected edits. To keep an independent
copy of the sound, [resolve the accepted revision](source.md#keep-an-accepted-qc-sound)
from the visit with its original catalog and evidence. A successful
resolution includes the protected values in the complete YAML. If a
field depends on the original grid or inventory, the result identifies
the requirement and leaves the session intact. Neither result verifies
that the preset was saved.

Keep the current title, model locations, routing and existing scene
assignments. Change supported controls, existing scene values or labels in
your copy. Use a live preview for approval. Apply requires muted monitoring
and the exact fresh preview ID.

```text
rigzen tone preview variation.yaml --catalog qc.json --evidence trial --session visit --device
rigzen tone apply variation.yaml --catalog qc.json --evidence trial --session visit --device --muted --approve PREVIEW_ID
```

An unchanged definition requests zero writes. Reconcile pending manual
changes before saving. An attached `tone mcp` editor can also use the
session's `start_id` for settings revisions. It cannot authorize structural
changes or saving.

### Preserved switches and MIDI

Rigzen can keep primary latching switches when the entire native preset
passes its structural checks. Each switch must have its own occupied cell,
an explicit latch mode and no custom label. The session shows the count
in `preserved_primary_latches`.

One bank-free Program Change in the first preset-load entry can also
stay in place. All other load, general and scene or switch entries must
be empty. Check `preserved_on_load` for the channel and zero-based PC,
including PC 0. These mappings stay read-only, outside the editable YAML.
In-place edits never switch presets or send MIDI. The CLI and attached
MCP editor reject a change to those protected bytes.

### Presets with protected plugins

When a selected preset contains plugin blocks, check the
`protected_plugins` map in the private result. It lists every protected
cell and model ID. Rigzen can consider **working edits only** to existing
shared numeric controls on other blocks. Each control needs trial
evidence from this QC and must reproduce its original native value
exactly. Leave the plugin map, all model positions, assets, bypass,
scene tables, labels, switches, MIDI and routing unchanged. Neither the
CLI nor MCP allows a variation, save, new placement or standalone
reconstruction from this visit. Seeing an installed plugin provides no
license evidence.

This mode requires the **same native catalog bytes** in both observations
and on every later connection. A new connection can rotate opaque model
tokens even when all declarations match. If that happens, adoption or
revision stops and reports the protected cells and the number of
candidate local controls per cell. Importing the catalog again cannot
make two different observations match. Leave the original preset intact
and keep the observation files unchanged.

For a qualifying visit, Rigzen compares the original native plugin and
bypass data at each address during preview, preflight, every intermediate
read and the independent final read. The complete grid comparison also
protects fields outside the edited controls. A manual change to a measured
control still participates in conflict checks. Any unexplained change
stops the visit.

## Save once to a distinct vacant position

The following save instructions apply only to visits without protected
plugin cells.

Choose a unique new title and a different vacant position. First review
the offline plan. For the one approved live attempt, add `--device --muted
--approve SAVE_ID` to the same command. Keep the same monitoring declarations.

```text
rigzen tone save variation.yaml --catalog qc.json --evidence trial --session visit --name "Stage Alternate" --position 12
```

A completed save checks the other 255 records, revisits the original
preset and compares its entire working grid, then recalls the variation
and checks its settings. Use the receipt's `saved_yaml` as the new
definition and keep the session for later `tone reopen`. If an attempt
is interrupted, inspect `tone status` with the same session and catalog
before taking any further action. Never retry an uncertain creation.

### Save a variation with an on-load Program Change

**Loading either QC preset can send the Program Change and discard
unsaved H90 changes.** Only use this workflow with the QC MIDI Out
connected to the reviewed H90 as the sole responder on channel 1.
Confirm PC 0 selects slot 1 and the mapping continues through PC 98
for slot 99. Keep other editors and controllers disconnected, monitoring
muted, and both devices idle throughout. Check that there are no unsaved
H90 edits.

Use a complete private H90 target capture with the exact mapped slot
already active. The slot needs a unique, supported saved program that
matches the clean working selection. Aliases, INIT, unresolved programs,
trial-only matches and different active slots block saving. You can keep
editing the selected QC sound if these conditions are unavailable.

Review the channel, PC, slot, destination and warning in the offline plan.

```text
rigzen tone save variation.yaml --catalog qc.json --evidence trial --session visit --name "Stage Alternate" --position 12 --paired-h90 h90-target
```

For one approved live attempt append `--device --muted --approve SAVE_ID
--confirm-h90-path` to that same command. The confirmation acknowledges
the wiring, exclusive responder, absence of unsaved edits and recall risk.
Rigzen checks the H90 before creation, after creation, after returning
to the original and after recalling the variation. Each full read must
match the reviewed target, including all 99 saved files. It closes each
device before opening the other and checks the QC again before each
operation. It never sends a separate Program Change or writes H90 settings.

The paired receipt records matching working selections. Since the target
was active at the start, those observations cannot prove that the MIDI
event was transmitted or caused a recall. They also cannot verify audio.
A mismatch or interruption stops the operation. Leave the devices in
place, inspect the private session with `tone status`, and check the QC
directory and H90 independently before any further action. Creation may
already have succeeded. Never repeat a send to complete an uncertain step.

## Offline results

On CorOS 4.1.0 observations, two existing presets passed offline adoption
and definition checks. One used parallel paths. The check rejected a
duplicate observation and a pair supplied in reverse time order. Neither
offline check started an editing session.

The protected-plugin path passed synthetic edit and drift checks with
identical catalog bytes. A separate pair of archived observations had
matching working grids and different native catalog bytes. The protected
visit was refused. No live plugin-preserving edit has been verified.

## Connected variation

On a full-size QC running CorOS 4.1.0, a Windows trial adopted an existing
one-block preset from two fresh reads. Rigzen received no original
creation journal. The [shared editor](source.md#edit-a-library-sound-on-one-device)
opened the independent definition, verified the starting sound without
a write, changed Gain to −1 dB in one request and verified a repeat with
zero requests. The library file stayed unchanged.

A separate save created one variation in a vacant position, returned to
the source and recalled the variation. The source grid matched the two
original reads byte for byte. The variation matched its creation, with all
255 unrelated directory records preserved. This trial had empty MIDI
tables and no plugin blocks. Paired variations still need a connected test.

## Limits

Adoption requires supported controls, matching device and catalog data,
and exact re-encoding of the editable settings. It rejects unsaved
changes, read-only or cloud presets, unsupported routes, active
sidechains, expression assignments, unsupported switches or MIDI actions,
unresolved dependencies and unknown asset choices. Native bytes outside
the edited fields remain protected throughout the visit. Working reads alone cannot
verify the independent stored bytes or the sound.
