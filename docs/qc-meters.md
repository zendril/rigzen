# Compare QC meter levels while playing

Use the QC's own meters to check a scene change, compare two presets or find where a signal drops out. Rigzen samples levels over USB. You play the guitar and select the sound. Rigzen leaves the preset, scene, routing, output levels and mutes alone. It neither records nor plays audio.

## Take two readings

Connect one full-size QC running CorOS 4.1.0. Close Cortex Control and other QC clients. Keep the pickup, guitar volume, picking and physical output settings consistent. Use the same riff for each pass.

1. Select the reference sound on the QC. Keep it selected for the whole reading.
2. Run the first command. At the play prompt, play continuously for eight seconds.
3. Manually select the second sound or change the setting you want to compare. Run the second command and play the riff again.
4. Compare the two files. This last step works with the QC disconnected.

```sh
rigzen qc-meter read --live --count-in --out reference.json
rigzen qc-meter read --live --count-in --out candidate.json
rigzen qc-meter compare reference.json candidate.json
```

Use a private directory. Each read prints one JSON take. The optional `--out` argument creates a new file and refuses to replace one. A take includes the preset name, position, scene, edit marker, window length, frame count and meter summaries. Keep both files out of public repositories.

`--seconds` accepts 1 through 30 and defaults to 8. Use equal lengths. `--count-in` gives a three-second countdown before opening the device. Wait for the play prompt while the QC connection starts. The live display runs on standard error in a terminal. Use `--live` to request it explicitly. The display refreshes at most ten times a second. The estimates in the take use the sampled frames, including those between screen updates.

## Read the result

| Display | JSON key | Meter |
| --- | --- | --- |
| In1 | `input1` | Guitar input 1 |
| Grid12 | `grid12` | Grid signal for outputs 1/2 |
| Grid34 | `grid34` | Grid signal for outputs 3/4 |
| Out12 | `out12` | XLR outputs 1/2 |
| Out34 | `out34` | Outputs 3/4 |
| HP | `headphones` | Headphones |

Each stereo reading uses the higher side. The peak is the highest observed level and the median is the middle of the sampled readings. A dash in the display or a JSON `null` means the meter was absent or the level was at the display floor. Check `readings` for how often that meter was present. An unused output can be blank even while another output is active.

Read `input_peak_delta_db` first. If `input_peak_mismatch` is true, the measured attacks differ by more than 1 dB. Repeat with a closer match before judging the change. For the same output tap, a positive `peak_delta_db` or `median_delta_db` means the candidate read higher. A gain correction is never applied automatically.

Comparison needs input signal and at least one shared output with enough readings in both takes. If the status reports no frames, too few samples or a missing signal, check your input and routing and play a fresh take. A full-scale reading also blocks comparison. Review levels before continuing. Changing the selected preset, scene or working grid during a take can invalidate the reading.

These are approximate meter levels. For integrated loudness and true peaks from the same recorded performance, use the [reamp comparison](audio.md).

## Use the meter assistant

For offline comparison, supply the two private takes at startup.

```sh
rigzen qc-meter mcp --reference reference.json --candidate candidate.json
```

For a live session, start the server with explicit device access.

```sh
rigzen qc-meter mcp --device --seconds 8
```

Startup never opens the QC. Inspect `qc_meter_status` for the two readings and the permitted duration. With device access enabled, ask the player to select a sound and call `qc_meter_read` with `{"slot":"reference"}`. Repeat with `{"slot":"candidate"}` after the player selects the second sound. Call `qc_meter_compare` to use the same comparison as the CLI.

A live request replaces one reading in memory. A failed capture clears that reading so an earlier take cannot be mistaken for the new one. The assistant accepts no file paths, does not write files and cannot enable hardware access during a session.
