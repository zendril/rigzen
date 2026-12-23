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
named-grid observations. Inspection cannot open an editing session.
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

## Save once to a distinct vacant position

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

## Offline results

On CorOS 4.1.0 observations, two existing presets passed offline adoption
and definition checks. One used parallel paths. The check rejected a
duplicate observation and a pair supplied in reverse time order. No
editing session was started. A separate device test is still needed to
verify a variation from an adopted preset.

## Limits

Adoption requires supported controls, matching device and catalog data,
and exact re-encoding of the editable settings. It rejects unsaved
changes, read-only or cloud presets, unsupported routes, active
sidechains, expression assignments, stomps, MIDI actions, unsupported
dependencies and unknown asset choices. Native bytes outside the edited
fields remain protected throughout the visit. Working reads alone cannot
verify the independent stored bytes or the sound.
