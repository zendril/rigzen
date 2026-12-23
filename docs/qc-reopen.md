# Reopen a saved QC tone

Use this when you want to hear a different setting on an existing [catalog tone](qc-catalog.md), keep its saved version, and optionally create a variation. Keep the final definition, the original private session and its catalog, library and model trials together. A capture or a standalone device snapshot cannot establish a verified save.

## Check the saved sound

First replay the original creation, departure and recall offline. Supply the final YAML or JSON that matches the verified sound. Repeat `--evidence` for every trial folder in the original session and include the original `--library` where applicable. Use those same options throughout.

```sh
rigzen tone reopen private/saved.yaml --session private/session --catalog private/catalog.json --evidence private/trials
```

Check `source_recall_verified` and the zero-based position. The offline check does not observe the device or start an editing session. On the QC, make sure the saved preset is already selected in the original local setlist on Scene A. Preserve any unsaved work before changing presets. Close other editors, isolate monitoring and use the same output declarations as for [auditioning](qc-catalog.md).

```sh
rigzen tone reopen private/saved.yaml --session private/session --catalog private/catalog.json --evidence private/trials --device
```

This reads the selected QC twice on Windows. It sends no preset selection or edit. It checks the unit, catalog, source record, title, settings, layout, scene and edit marker. An unrelated position may have changed since the original save. During a visit the entire setlist must remain stable. A clean preset that differs from the verified recall, an unexplained unsaved marker or an unsupported change stops reopening. Supported manual controls on an edited grid appear in `pending_manual_changes`.

## Make working edits

Use the returned `editing_session` path for `VISIT` below. Keep the original title, model positions and routing in the revised definition. Change supported controls, scene settings or mixer levels in a private draft. Both mixers in a [two-split tone](qc-routing.md) retain separate assignments. A preview without `--device` uses only the last verified state.

```sh
rigzen tone preview private/edit.yaml --session VISIT --catalog private/catalog.json --evidence private/trials --device
rigzen tone apply private/edit.yaml --session VISIT --catalog private/catalog.json --evidence private/trials --device --muted --approve PREVIEW_ID
rigzen tone status --session VISIT --catalog private/catalog.json --evidence private/trials
```

Review the changes before approving the exact `preview_id`. An apply checks the grid again, verifies each requested edit and returns to Scene A. A matching draft causes zero QC writes. Unrelated manual changes stay in place. A conflict blocks the revision. To accept a manual setting, inspect `manual_revision.yaml` when available, then preview and apply the reconciled definition. A matching adoption needs no edit. Keep the original save and the visit directory intact for replay.

If you turn the final edited control back to its saved value, the QC can clear its edit marker. Rigzen accepts a clean state only when the entire working grid matches the original verified recall. During a scene change, it can wait briefly for the selected scene and the marker to settle without resending the edit. A different clean grid or an unexpected preset or scene stops the revision.

A saved mirrored stereo selector or explicit sidechain appears in `checked_route`. The visit checks it again against the saved definition and the fresh grid. You can revise supported controls, including shared numeric values on the two sidechain blocks, while the route stays fixed. A variation must preserve the same route. Changing the stereo selector or sidechain source requires a separate working session.

For a conversational edit, attach the assistant to `VISIT` using the **new** `start_id` from reopening. Attachment and status replay the journal offline. The assistant can preview and apply settings for one hour. It cannot switch presets, change routing, insert or remove blocks, save or discard.

```sh
rigzen tone mcp --session VISIT --catalog private/catalog.json --evidence private/trials --device --muted --approve START_ID
```

## Save a separate variation

After applying an actual change and reconciling manual edits, choose a different vacant position in the same local setlist and a unique safe name. Use the current edited definition with the **original** title as input. Review the offline plan, including the destination, original position and isolation declarations. Approve its separate `save_id` only to create and recall this variation.

```sh
rigzen tone save private/edit.yaml --session VISIT --catalog private/catalog.json --evidence private/trials --position FREE --name "Other Mix"
rigzen tone save private/edit.yaml --session VISIT --catalog private/catalog.json --evidence private/trials --position FREE --name "Other Mix" --device --muted --approve SAVE_ID
```

The plan permits one native CREATE. The QC must select the new position cleanly and all 255 unrelated directory records must survive unchanged. Rigzen returns to the original position, checks its working bytes against the original verified recall and selects the variation again. It checks the new title, settings and all 256 directory records after recall. This is evidence of recall only. It does not prove independent extraction of the stored file or verify the sound by ear.

Keep `saved_yaml` from the successful result as the definition of the new variation. Offline `tone status` also exposes it under `persistence.saved_yaml`. To reopen the variation, pass this YAML and `--session VISIT`. To return to the original later, use its own saved YAML and parent session. Each visit allows a single save attempt. A journal supports up to 16 nested visits. After any uncertain edit, CREATE or switch, preserve the journal and inspect status and the QC before proceeding. Never repeat the operation blindly.

## Connected result

On a full-size QC running CorOS 4.1.0, a Windows session reopened a verified two-split save. Three changes across two blocks and one mixer took five requests, including visits to Scene B and back to A. A repeat preview requested zero writes. One CREATE and two selections verified the edited variation in a different vacant position, the original preset's working bytes and all 255 unrelated directory records. These checks did not assess audio or extract an independent file from storage.

A separate test saved the row 3 stereo splitter in Normal mode. After departure and recall, all eight scene values matched on both mirrored selectors and all 255 unrelated records were unchanged. Reopening checked the selectors again. The unchanged definition required zero writes. An offline preview against that visit requested one edit for a tone change and rejected a switch to Split, both alone and alongside the tone change.
