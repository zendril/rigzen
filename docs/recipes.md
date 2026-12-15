# Draft and review a tone recipe

A schema 1 recipe records the observed setting in `base` and the desired setting in `value`. Keep the original export. A recipe describes selected controls and omits native data needed for recovery.

For [capture folders and profiles](profiles.md), keep the generated `capture_id` unchanged. Review `captures.warnings` in the plan. The recipe is bound to the selected evidence and can only be previewed with those inputs. Loose-file recipes retain their three-way review and H90 rendering workflow.

## One scene

```sh
rigzen recipe --demo --block R1C1 --scene B --out lead.yaml
```

Set `value` to `3.0` and leave the other fields as generated. The resulting synthetic example looks like this.

```yaml
schema: 1
qc:
  name: Soundcheck
  firmware: synthetic
  controls:
    - address: R1C1.param[0]
      model: 16005
      scene: B
      control: LEVEL
      unit: dB
      base: 1.8155250180786737
      value: 3.0
```

Run `rigzen plan lead.yaml --demo`. The target is an absolute 3 dB control setting. The increase from the base is about 1.18 dB. The example predicts no particular listening level.

For a real QC snapshot use `--qc before.pb` or `--qc before.json` in place of `--demo`. Use the same export format for subsequent plans. Diagnostic JSON includes firmware while a bare preset has no firmware evidence. The block filter matches one complete address, including any lane index. A scene filter excludes static controls. Omit the scene to include supported static and scene settings. Omit both filters for the full draft.

The draft includes continuous QC controls with a known conversion. Unsupported switches, ambiguous static values and unrecognized models stay outside the recipe. Use `inspect` to see their raw values. QC plans are previews only.

## Review against a fresh export

```sh
rigzen plan lead.yaml --qc current.pb
```

Use this command with a recipe originally drafted from the corresponding real preset. Keep `base` intact when editing by hand or asking an AI to propose changes. You can remove rows you want to leave outside the preview. Each retained address and scene must be unique. The 512 KiB limit applies to one YAML document. Rigzen checks names, firmware where supplied, effect layout, model, unit, scene assignment, supported selectors and ranges.

| Result | Interpretation | Render behavior |
| --- | --- | --- |
| `unchanged` | Base, observed and desired values match at native precision. | Counted and left alone. |
| `change` | Observed matches base and the target differs. | Eligible for a local H90 edit. |
| `preserve_manual` | Observed changed and the recipe did not request a change. | Keep the observed setting. |
| `already_applied` | Observed already matches a changed target. | Leave it alone. |
| `conflict` | Observed and desired both differ from the base and from each other. | Stop. The CLI prints the plan and exits unsuccessfully. |

Resolve conflicts by inspecting the latest source and drafting a new recipe with the intended changes. A name alone cannot establish device or slot identity. The baseline is supplied by the author. The plan checks only listed controls. Use `diff` for broader comparisons and `links` to check for shared programs before considering any downstream import.

## Create a derived H90 file

Start from a supported [native layout](h90.md). Choose a file in a private folder. The following example selects side A. Omit `--block A` to include both sides.

```sh
rigzen recipe --h90 original.pgm90 --block A --out effect.yaml
```

Edit one or more `value` fields. Addresses include the side, for example `A.mmix` for Room mix or `B.dcay` for Spring decay in a Rotary + Spring pair. The `raw` unit means the native scale. Preserve the layout and key even when two effects share a control name.

```sh
rigzen plan effect.yaml --h90 original.pgm90
rigzen render effect.yaml --h90 original.pgm90 --plan-id REVIEWED_ID --out candidate.pgm90
rigzen diff h90 original.pgm90 candidate.pgm90
rigzen plan effect.yaml --h90 candidate.pgm90
```

Review the printed differences before replacing `REVIEWED_ID` with the complete `plan_id`. The ID binds the parsed recipe, input digests and computed plan. Replan with only the H90 source if the original preview included other inputs. The ID guards against stale files and accidental changes. Anyone with the files can compute it.

The renderer requires a standalone H90 recipe, a matching plan, at least one pending edit and a new output path. It checks the native layout, decodes the result and verifies the file on disk. Reject a candidate with any unexpected differences. The final plan should show the edited controls as `already_applied`.

Derived files retain the original program identity and assignments. Importing one could affect other presets that reference the program. No editor import, device save or sound quality is implied by this workflow.
