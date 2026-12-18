# Choose and revise tone controls

Keep one private [QC tone definition](source.md#create-and-iterate-on-a-qc-tone) in YAML or JSON. Use `rigzen tone models 6012` or the assistant's `tone_models` tool with `{"id":6012}` to look up the Dual Delay. For a 300 ms left delay and a 6 dB output cut, the complete sound can be this small.

```yaml
format: rigzen.tone
version: 1
name: Chime
blocks:
  R1C1: {id: 6012, controls: {"DELAY TIME L (ms)": 300}}
  R1C5: {id: 16005, controls: {"LEVEL (dB)": -6}}
```

## Try the same change twice

Use a private folder and a new simulation session. Save the definition as `sound.yaml`.

```sh
rigzen tone check sound.yaml
rigzen tone apply sound.yaml --simulate --session rehearsal
```

Change only `300` to `320` in that file, then preview, apply and repeat.

```sh
rigzen tone preview sound.yaml --simulate --session rehearsal
rigzen tone apply sound.yaml --simulate --session rehearsal
rigzen tone apply sound.yaml --simulate --session rehearsal
```

The first revision changes one setting. The repeat has `request_count` zero and the same `working_sha256`. No preset switch or rebuild is needed. In an offline `rigzen tone mcp` session, the same revision uses `tone_adjust` with `{"at":"R1C1","control":"DELAY TIME L (ms)","value":320}`, followed by `tone_apply` with that preview's ID.

Rigzen includes `SYNC L: false` for this time control. An explicit contradiction is an error. If a player manually enables sync, re-entering the same displayed time leaves that change alone. Requesting a different time while sync conflicts blocks the entire revision. Resolve pending manual differences in the definition before a [separate save](source.md#save-only-the-accepted-result). The rehearsal cannot establish sound or persistence.

## Read a control description

| Field | How to use it |
| --- | --- |
| `key`, `domain` | Copy the exact key including units. Use a number for a continuous control and a boolean for a switch. Quoted numbers and unit suffixes in values are invalid. |
| `shared`, `scenes`, `requires` | Check whether a shared scalar or a scene map is allowed and which mode switch the control requires. |
| `access.inspect`, `access.author` | Distinguish native from display information. A null input type leaves this key unavailable for authoring. Cabinet levels can have a separate `working_level` key. |
| `access.tone_session`, `access.direct_edit` | The former reports prerequisites for the tone workflow. The latter describes the separate QC parameter editor. Discovery grants no device access. |
| `target_status`, `target_conflict`, `catalog_conflict` | With a verified local catalog, check model and control compatibility. A conflict anywhere on a required model blocks that model, even if the revision addresses another field. |
| `catalog_default_status`, `catalog_default_value` | Only a declared, validated default has a typed value. The original `catalog_default` is untrusted text. Omitted settings inherit actual insertion values in a working session. |

### Numeric precision

Rigzen treats `300` and `300.0` as the same number in new definitions. It preserves fractional intent and shortens a preview only when the shorter number reproduces the exact native float. An unchanged native value needs no parameter write. Existing private checkpoints retain their original identity.

In the reviewed registry, `steps` counts display positions. An explicit `step_size` is an input increment from the minimum. Linear and skewed ranges convert in both directions. A `linear_points` table contains pairs of display and normalized values. Both axes must increase strictly. The table replaces the skew calculation. Unknown constants, ambiguous modes and out-of-range requests have no guessed conversion.

The QC archive reader retains point axes and dynamic flags alongside bounds, skew, units, display counts, choices and mode dependencies. [Catalog drafts](qc-catalog.md#create-a-catalog-draft) can estimate positions from a complete, strictly increasing table. Dynamic controls remain unavailable. A table alone cannot verify a native conversion or authorize a device edit. See `catalog_limits` in discovery or `target_catalog.limits` in a catalog check.

## H90 working observations

The [H90 workflow](h90.md#refine-the-selected-h90-program) is independent. With an offline target archive, `tone models --h90 --capture TARGET` and `h90_models` report the effect version, side and tempo mode. Use a control's native `address` and `value_property` for comparison. Its position in the returned list can change.

The numeric `value`, `normalized_knob` and formatted `display` are separate observations. A numeric display alone cannot establish an accepted text format. `direct_text.eligible_for_preview` requires a reviewed combination of firmware, effect, mode, side and parameter. Room v3 Mix on A is the reference case. `verified_percent` lists historical observations within the formatting range. A wrong address or a different numeric readback fails verification even if the displayed number looks right. These results are advisory and cannot authorize edits or saving.
