# Quad Cortex export inspection

Use either a decoded diagnostic JSON file or the matching raw `BinaryPreset` protobuf bytes.

```sh
rigzen inspect --qc ../private/snapshot.pb
rigzen compare B D --qc ../private/snapshot.json
```

The reader accepts the observed CorOS 4.1 full-size grid layout. This support covers offline analysis. It does not establish that another firmware layout, a device backup, or a compressed transport message is interchangeable with a preset.

## Inputs

- The JSON format is an envelope with `firmware`, optional `active_scene` (0 through 7 or null), and a decoded `preset` object using the original protobuf field names. The file limit is 4 MiB.
- A `.pb` file contains one unframed `BinaryPreset`. Its limit is 256 KiB to bound expansion of repeated protobuf messages. Firmware and active scene are unknown and reported as null. Default scene is read from the preset.
- Both inputs require four chains, eight grid cells per chain, a matching bypass matrix and eight scene labels. Each occupied grid cell needs eight bypass records. An empty bypass record inside a scene array encodes false. Each scene-assigned parameter needs eight typed values.

The input format is selected by content. An object starting with `{` after leading whitespace uses the JSON path. The binary decoder reads only supported fields. These reports omit private author and cloud metadata and cannot be used to recreate, write or restore the original bytes. Reports still include user labels, preset names, string parameters such as IR selections, numeric controls and MIDI settings. Keep them private unless intentionally shared.

## Reading a report

- `routes` shows raw port IDs and split/mix control points per row. Grid cells use one-based addresses such as `R2C5`. Bracketed parameter and lane indices start at zero. The lane address `R2.mixer[0]` is distinct from any grid column.
- `models` contains the model ID at each occupied address. `model_names` adds known labels.
- `scene_controls` holds A–H values for scene-assigned parameters and recorded bypass flags. `static_controls` retains the supplied copies of each non-scene parameter. Repeated static values do not establish a scene assignment.
- `parameters` includes conversion details and an array of display values for recognized continuous controls. A null display entry means the corresponding raw value could not be converted. Units such as `knob` and `position` describe device scales. Only `dB` denotes decibels.
- `midi` retains the three positional message arrays, including empty slots and unsigned sentinel values. `type`, `channel`, `param1`, `param2` and `param3` are native fields. A raw Program Change number does not determine the destination device, active playlist or displayed slot by itself.

Scene comparison considers only `scene_controls`. Known continuous changes additionally show control name, unit and display values when available. Exact raw values drive comparison. MIDI, static settings, expression mappings and unrelated metadata are outside a scene diff. No report proves that edits are saved or that two scenes sound alike.

The inspection adds `performance` and `bypass_modes` for file comparisons. Use [the QC patch](recipes.md#read-only-qc-patch) for a scene-focused view and explicit coverage. A Program Change with `type` 3 and omitted `param3` retains program number 0. An empty record has `type` 0 and cannot create a link.

## Catalog coverage

The [model registry](install.md#look-up-models-and-controls) covers selected model IDs and controls. Run `rigzen models --qc 46` to see one model’s units, conversions and edit permissions. Unresolved ranges stay protected.

| Family | Model IDs with names | Examples of supported conversions |
| --- | --- | --- |
| Boost and drive | 8, 10, 45, 46 | Volume, gain, tone, level |
| Amps | 1028, 1139, 1181, 1183 | Distinct knob ranges, skewed output in dB |
| Filters and dynamics | 4003, 4005, 5005, 5011, 24003 | Cut frequencies, EQ bands, compressor attack and release |
| Lanes and utility | 10002, 10004, 11000, 13008, 16005, 23000, 28000 | Mixer trims, FX loop mix, final gain, input gain and splitter balance. |
| Mono cabinets | 12025, 12033, 12036, 12079, 12081 | Mic position and distance, pan, cuts, output |
| Stereo cabinets | 32078 | Balance, distance, position, cuts, output and room levels |
| Delay, modulation, reverb and pitch | 6012, 7024, 8012, 18001 | Mix, delay times, modulation depth, reverb decay |

Continuous display conversion uses `min + (max - min) * raw^(1 / skew)` only for normalized floats in [0, 1]. This preserves distinctions such as 1–10 and 0–10 amp controls and 0–1 and 0–10 cabinet travel. Unresolved mic levels and loop trims, discrete switches, unknown models and unrecognized indices stay raw. Controls are settings. They do not establish measured loudness, phase alignment or acoustic blend.

## Find potential shared H90 programs

```sh
rigzen links --sysex playlist.syx --channel 7 --first-pc 0 --qc one.pb --qc two.json
```

Supply the MIDI channel (1–16) and the raw Program Change number (0–127) that selects playlist slot 1. With `--first-pc 0`, PC 11 points to displayed slot 12. Rigzen uses the playlist's explicit slot numbers. It groups references by native program identity so repeated names stay separate and aliased slots remain visible. The `shared` flag marks multiple supplied QC references or multiple H90 positions for one identity. Native program identifiers are omitted.

Each reference includes its zero-based `qc_index` in the input order and zero-based `midi_index` in the on-load table. A candidate requires one matching on-load PC (type 3) with the observed pair of unsigned sentinel bank fields. Other bank values, ambiguous PCs and unknown targets remain unresolved. Check `unresolved` even when a candidate appears. Incomplete MIDI tables and any additional messages are recorded there. General messages do not establish scene-change behavior.

This is a linear mapping hypothesis across files. The command cannot verify cabling, MIDI filtering or custom mappings, actual recall, or dependencies absent from the supplied inputs. Never use an empty report as proof that a program is safe to overwrite.
