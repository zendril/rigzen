# Choose a QC scene and its H90 program

Use `rig-scene` on Windows to select a scene and a saved program together. Rigzen runs on the computer and can send one QC scene request followed by one USB MIDI Program Change to the H90. Omitting `--scene` follows the scene in the reviewed QC observation. A matching scene or program takes zero requests on that device.

This operation leaves preset contents and MIDI tables alone. There is no background listener. For automatic selection by the QC itself on **preset load**, use the separate [paired installation](qc-usb.md#install-and-verify-a-paired-qc-preset) workflow. A matching pair of observations cannot establish that a scene switch transmitted MIDI.

The [Neural DSP manual](https://neuraldsp.com/manual/quad-cortex) describes a Program Change assigned to a footswitch press. This is a separate trigger. A scene selected by the computer does not demonstrate the behavior of that footswitch on CorOS 4.1.0.

## Make a private map

Use complete, verified target archives of the current clean QC preset and all 99 saved H90 programs. Obtain new observations with explicitly authorized `read qc --target --out QC` and `read h90 --playlist --target --out PEDAL` commands. Keep both directories and the map private. Use a named, local QC preset with empty MIDI tables. Do not use a working buffer with unsaved changes on either device.

```sh
rigzen rig-scene --qc QC --playlist PEDAL
```

Choose exact names and one-based H90 positions from the returned programs. Each destination must have a unique saved identity and a layout Rigzen can compare independently after selection. A qualifying program reference can extend the list as described below. The QC position is zero-based in its current setlist. This example uses synthetic names.

```yaml
format: rigzen.scene-map
version: 1
preset: Club Clean
position: 12
scenes:
  A: {slot: 2, name: Room}
  B: {slot: 3, name: Lead Echo}
```

## Include a saved library sound

A [separately saved and recalled Hall with Thru](h90-live-save.md) can also participate. Supply the complete, clean H90 target from that recall as `--reference RECALLED/after`. Repeat the option for each referenced slot. Use the same references for discovery, preview, execution, offline verification and MCP.

```sh
rigzen rig-scene --qc QC --playlist PEDAL --reference RECALLED/after
rigzen rig-scene --qc QC --playlist PEDAL --reference RECALLED/after --map pair.yaml --scene B
```

The reference must match the pedal, profile and all 99 saved files. Rigzen checks a unique Hall A and Thru B program in series, all ten knobs at native precision, 39 properties, 12 controller targets and both native assignment records. It requires a matching working fingerprint on entry and before leaving the reference, plus both notifications on each program change. If the playlist changes, refresh the references before planning another selection. The checks do not establish physical controller behavior. Additional library programs can qualify when both effects use native control objects without assignments. These require an exact match for every knob, linked position and subdivision, matching series or parallel routing, all 39 properties, all 12 targets, and no unresolved settings or controller records. Looper is excluded. For maps that include these references, review `reference_requirements.layouts_by_slot`. The reference for each mapped position must match the same complete saved playlist.

Offline CLI and MCP previews agreed on all five scenes in a map combining a standard program, two different Hall and Thru sounds, Wormhole with SP2016 Reverb, and VocalShiftMIDI with Mute. The latter two each had 24 matching knobs. Wormhole with SP2016 Reverb had four matching linked values and VocalShiftMIDI with Mute had one. A live transition needs its own verification.

## Preview, select and verify

```sh
rigzen rig-scene --qc QC --playlist PEDAL --map pair.yaml --scene B
rigzen rig-scene --qc QC --playlist PEDAL --map pair.yaml --scene B --execute --approve PLAN_ID --muted --confirm-clean --confirm-pc-map --out RUN
rigzen rig-scene --qc QC --playlist PEDAL --map pair.yaml --scene B --verify RUN
```

Review both names, positions, the requested scene, channel and request counts. The execution example requires isolated monitoring, no competing editor, no pending changes and an isolated H90 MIDI path on channel 1 with PC 0 for position 1. Use `--xlr-disconnected` or `--headphones-off` only when the corresponding physical condition holds, with the same declarations for preview, execution and verification. Rigzen does not change output settings. Review a fresh plan for a subsequent selection.

Rigzen rechecks the H90 playlist, confirms the QC grid, setlist and output state, then verifies the selected scene. It checks the scene again before the final pedal preflight. After a Program Change it compares the H90 working selection with the intended save and all saved programs with the original playlist. A final QC read confirms the scene and unchanged grid and directory. These are separate operations. A partial failure can leave one device changed. Inspect both devices and keep the private journal. Never repeat a possible delivery or assume an automatic return.

For offline MCP, start `rigzen rig-scene --qc QC --playlist PEDAL --mcp`. Call `rig_scene_preview` with no arguments to list eligible programs or pass the complete `map_yaml` and optional `scene` to review a plan. The tool cannot open a device or execute the plan.

## Windows verification

On a full-size QC with CorOS 4.1.0 and an H90 with firmware 1.13.3.91, the computer selected scene B and a different H90 program. The first selection sent one request to each device. Repeating it sent neither request. A separate return to A and its original program took one request per device. The QC grid and directory, all 99 H90 programs and the original working data matched on return. A second complete run used a separately saved Hall and Thru reference. Entering and leaving that sound passed the notification and working checks. The matching repeat again sent zero selection requests. Earlier trials stopped before sending MIDI when a new QC session lacked the catalog read that starts the state stream. Reading the catalog on every new handle resolved that interruption.

After the [assignment test](h90-native.md#adjust-a-knob-or-an-existing-assignment) changed the playlist, new references for all four library programs passed. On the five-scene map the computer selected the saved live edit, the separate Hall with changed controller endpoints, Wormhole with SP2016 Reverb and VocalShiftMIDI with Mute in sequence. Each change took one request per device. Repeating the last pair took zero. A separate return restored the original working data on both devices. All 256 QC directory records and 99 H90 saved programs stayed unchanged during the sequence. Native scene-triggered MIDI and audible transitions remain unverified.
