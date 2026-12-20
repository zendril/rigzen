# Linked QC settings and Looper X menus

Use a [private CorOS 4.1.0 catalog](qc-catalog.md#create-a-catalog-draft) with `tone models ID --catalog FILE` or `tone_models` in the offline catalog assistant. Apply related changes together with `tone adjust --changes` or the `changes` list in `tone_adjust`. Rigzen validates the final combination before staging a revision.

## Review a Multivoicer choice

For Multivoicer (18012), inspect `coupled_settings.groups`. Each entry gives the settings at insertion and the four changes seen alongside one selector change. The observations came from **separate unsaved trials**. The QC changed more than the requested selector, so both trials stopped. Independent reads confirmed the resulting grids. The trials did not verify an inverse edit, a save or the sound.

To include all four voice settings in the draft, use one complete `observed` map as the block's `controls`. For example, this definition uses the observed Big Unison choice.

```yaml
format: rigzen.tone
version: 1
name: Harmony
blocks:
  R1C1:
    id: 18012
    controls:
      VOICING: "Other¤Big Unison (8-8-R-8-8)"
      V1 INTERVAL: "+8th"
      V2 INTERVAL: "-15th"
      V3 INTERVAL: "-8th"
      V4 INTERVAL: "+15th"
```

The other observation used `MIDI CH: "1"` and set `V1 ACTIVE` through `V4 ACTIVE` to `"No"`. Keep those labels quoted. Omit the other selector or set it to `"Off"`. Rigzen rejects a partial group, an unmatched value or two active selectors with explicit voice fields. To switch groups, remove the first group's fields and add the second group's fields in one revision.

A selector alone remains valid draft intent. Check `signal_chain[].coupled_settings` for `selector_only` or `observed_group`. No implicit voice settings are added. Neither selector nor its four dependent fields can be sent as a working edit. In particular, a continuous GLISSANDO setting occupies the declared switch address for the voice fields. Rigzen does not treat it as a switch.

## Set the right side of a dual delay

Look for `requires_all` on a control. A draft supplies both required switches when omitted and rejects contradictory choices. For example, on Crystal Delay (6026) the following command selects Dual mode and enables sync.

```sh
rigzen tone adjust delay.yaml --catalog private/catalog.json --at R1C2 --control "SYNC NOTE R" --value "1/8D" --yaml
```

To change to milliseconds, remove the subdivision, disable sync and set the right delay time together. Remove any other sync-only settings in the same revision.

```sh
rigzen tone adjust delay.yaml --catalog private/catalog.json --changes '[{"at":"R1C2","control":"SYNC NOTE R","value":{"inherit":true}},{"at":"R1C2","control":"SYNC","value":false},{"at":"R1C2","control":"DELAY TIME R (ms)","value":300}]' --yaml
```

The same two controls are available on models 6025 and 6030 on the checked catalog. Model 6027 declares a percentage range for its two-position mode. This ambiguous mode stays protected. Two-switch combinations are shared draft settings only. An isolated test of either switch does not verify the sequence.

## Choose a named mode

Look at `requires` and `requires_one_of` in `tone_models`. When exactly one named mode applies, Rigzen includes it in the draft automatically. For example, setting `FATSO MIX (%)` on model 18009 selects `MODE: FATSO`. When multiple modes qualify, supply one of the listed labels. Rigzen leaves the choice to you even when a catalog default is present.

For example, on Micro Processor (ST) (7039), set `MOD SOURCE` to `LFO` or `LFO Stereo` alongside `LFO RATE (Hz)`. An envelope source would require `ENV GAIN (dB)` instead. To switch, remove the previous dependent setting in the same revision.

`Ø CENTER` and `Ø SHIFT (%)` on Phase Doctor (16016) and `READ POINT` on Glitch (26005) also use this rule. These named dependencies are draft-only. Nested mode choices such as Phase Doctor's right-side controls and the inverse step condition on Pitch Correction (18013) remain available for inspection with `tone_catalog`. Rigzen does not infer their activation rules.

## Configure Looper X without starting it

For Looper X (27000), `looper.draft_menus` lists the eight supported configuration menus. Use the exact choice labels under `controls`. For example, a block can use the following settings.

```yaml
id: 27000
controls:
  RECORD MODE: Momentary
  OVERDUB MODE: Toggle
  DUPLICATE MODE: Sync
  PUNCH MODE: Momentary
  QUANTIZE: "4 Beats"
  PRE ROLL: "1 BAR"
  METRONOME MUTE: MUTE
  REC. LENGTH: "8 BARS"
```

Each menu starts as `draft_only`. In `tone models 27000`, check `looper.trial_menus` for the names that match the reviewed CorOS 4.1.0 declaration. The ordinary numeric trial and `--extended` leave these menus alone.

Preview one menu offline using a private capture of a clean blank and a different vacant position in its setlist. Substitute the correct path and zero-based spare position for your QC.

```sh
rigzen qc-catalog verify --capture private/blank --spare 7 --id 27000 --looper-menu "PRE ROLL"
```

The preview sends no requests. Review the choices and request count before authorizing an isolated trial. PRE ROLL requires three changes and three reversals. REC. LENGTH requires 32 of each. Each menu requires its own approval and a new private journal.

During the trial, Rigzen inserts Looper X on disconnected R3C1 and checks all 24 shared values, including the eight idle actions, Grid routing and MIDI clock start off. It then selects each alternative separately, restoring the exact insertion after each. Any unexpected state stops the trial. Inspect the private journal and current QC before taking another action.

Supply each completed trial folder with `--evidence` when checking the model or preparing a working session. Only a complete replay of all requests, full-grid readbacks, reversals, the alternate blank and the exact starting blank adds the menu to `looper.connected_menu_keys`. Use the same QC and firmware catalog. A fresh insertion must match the reviewed values. Menu changes are shared across all scenes. Keep the separate numeric trial evidence for playback level, overdub level and threshold. A menu trial alone leaves `catalog_session.requires_numeric_trial` set.

On a full-size QC with CorOS 4.1.0, all eight menus passed **49 changes and 49 exact reversals** on the disconnected row. These covered every alternative to the eight insertion choices. Each trial returned to the clean starting blank with the directory unchanged. Offline CLI and MCP discovery agreed on all eight supported menus when given the completed journals and the earlier numeric trial.

The filter curves remain unresolved. Bypass, routing, clock start, recording, playback and other transport actions stay protected. MIDI clock start can trigger recording, as described in the [Quad Cortex manual](https://neuraldsp.com/manual/quad-cortex). These checks make no claim about timing, audio or persistence.
