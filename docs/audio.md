# Compare levels with a repeatable guitar input

Play one dry performance through several sounds, then compare how loud they are, how much headroom remains and how each one handles the quieter passages. Use **the same DI, send gain, scene settings and output trim** for a repeatable comparison. This measures the processed digital return. It cannot measure speaker SPL, reconstruct the position of the volume knob or tell whether a preset is saved.

## Try it in silence

For automatic QC selection, routing, readback and restoration, see [Run a guarded level sweep](sweep.md). The `audio measure` instructions below cover manual switching.

```sh
rigzen audio demo --out level-demo
rigzen audio compare level-demo
rigzen summary --audio level-demo
```

Open `level-demo/rigzen-levels.html` to see a comparison. The example uses a synthesized tone and three known gains. The last pass is 6.02 LU below the first. All three commands run offline. The report contains no playable media or remote assets.

## Choose a DI

Use mono, 48 kHz PCM16/24/32 or float32 WAV with 3–60 seconds of playing. A dry signal straight from the guitar works well. Include light single notes, stronger picking and chords. Leave their relative levels intact. Use a private directory outside version control.

The optional `cargo xtask prepare-di` command assembles 30 seconds of direct guitar input from the [Guitar-TECHS dataset](https://zenodo.org/records/14963133). From a source checkout with an existing `private` directory, choose a **new** destination. Use a local ZIP for offline preparation or explicitly request a download with `curl`.

```sh
cargo xtask prepare-di --archive P3_music.zip --out private/guitar
cargo xtask prepare-di --download --out private/guitar
```

Only `--download` fetches the archive. The helper checks its SHA-256 before extracting the left channel of three direct-input excerpts (P3 performances 05, 02, 06). It joins the excerpts with 10 ms edge fades, leaving the original differences in dynamics. Keep `CREDITS.txt` with `reference.wav`. The [dataset authors](https://guitar-techs.github.io/) released the audio under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Rigzen ships no recordings. Neither builds nor tests run this download.

## Plan the passes

```sh
rigzen audio measure reference.wav --pass "Reference" --pass "Clean loop off" --pass "Clean loop on"
```

This previews the plan without touching a driver or creating files. Supply 2–8 distinct labels. Each label describes the setting you will select manually. For a loop test, keep the second sound and scene fixed. Bypass the **QC FX Loop block** on the first clean pass, then engage that same block with the intended H90 program active. Bypassing just the pedal still leaves the sends, cables, converter and returns in the path.

The default `--attenuation-db 12` reduces every sample by 12 dB. Use a fixed value from 0–48 dB for a whole session. Rigzen rejects peaks above −6 dBFS, sends quieter than −60 dBFS peak and unusable sources. It applies 5 ms edge ramps, one second of leading silence and three seconds of trailing silence. No automatic gain adjustment runs between passes. The send hash covers the complete padded float WAV. Driver format conversion happens afterwards. A borrowed DI provides a repeatable reference. Your own guitar may drive the patch differently.

## Isolate the speakers first

**Keep the physical speaker outputs muted. Switch off or disconnect the monitors and remove headphones before the first live pass and while changing routes.** Rigzen cannot verify physical isolation or the active grid. A software mute may sit elsewhere in the path. Disconnect other listening paths and disable DAW input monitoring. Keep analog inputs quiet.

Use temporary test copies of your sounds. Preserve your originals, expression settings, internal row connections, pans, mix and final output-block level. Write down the original output level before changing the routing and check it again afterwards. The [Quad Cortex manual, Computer Integration](https://neuraldsp.com/manual/quad-cortex) describes the eight USB channels in each direction.

1. Set each grid source that takes the guitar DI to **USB Input 5**. Leave internal row feeds and external FX returns alone.
2. Route the processed stereo mix **only** to grid **USB Output 7/8**. Remove Multi Out and parallel routes to speakers or other monitoring paths. If the intended routing or stereo pair is unavailable, stop.
3. Keep the processed grid, USB output block and any required effect sends/returns active. Muting that path, including a global tuner mute, can silence the measurement. Keep monitor outputs isolated throughout. Never raise the master to chase a silent return.
4. Verify the scene, block bypass states and H90 selection before each pass. Let earlier effects decay. Keep master, pedal and external gain settings fixed. Other than selecting the next sound, only change the factor being tested.

```text
Rigzen USB 5 → QC grid → optional FX loop → grid USB 7/8 → Rigzen capture
```

### Verify a temporary route

On the [Quad Cortex](https://neuraldsp.com/manual/quad-cortex), press and hold the last output block to read Volume, Pan, Mute and Solo. In Cortex Control, select that block and read **Lane output control**. Record those settings and the scene before changing the destination. Select USB Output 7/8 and check the same controls on the same row again. Also confirm the input gain and gate settings after substituting USB Input 5. The physical monitor mutes are separate. Leave them in place.

For an offline check, compare the working files from two [verified QC captures](qc-usb.md), one with normal routing and one with the USB route. Close Cortex Control before a hardware read. The diff itself only reads files.

```sh
rigzen diff qc before/working.pb usb/working.pb
```

For a single guitar input and one final stereo output, expect only the corresponding input and output port changes in the decoded grid. A different scene, lane level or pan deserves a closer look. Check the selected scene separately in the editor or capture report. A file comparison cannot confirm physical isolation or which settings were saved.

To test a level adjustment, make one temporary change to the final lane volume after the effects. Repeat with the same DI, attenuation and signal path. Compare the result to the playing sound you want to match. Check both the overall reading and the separate passages. An average match can still leave a large difference on softer notes. When finished, keep the speakers isolated until you have verified the normal inputs, outputs and lane settings again.

### Check the grid if the meters stay dark

A chain that crosses multiple rows can start and finish on different rows. Keep the links between them intact. Tap the input block where the guitar enters to select USB 5. Tap the output after the last effect to select USB 7/8.

If USB 5 shows activity but both returns stay silent, leave the monitors isolated. Wait for the pass to end, cancel at the next prompt and check the selected sound, the two endpoints and the lane controls. Keep the physical mutes on. A silent return cannot establish a useful level difference. Start a fresh session after correcting the route.

### Windows live pass (experimental)

Use the [Neural DSP Windows ASIO driver](https://neuraldsp.com/getting-started/using-quad-cortex-as-an-audio-interface). Check with `rigzen audio drivers`. An empty list means Rigzen found no eligible registered driver. Cortex Control and the full-size [Quad Cortex Windows installer](https://neuraldsp.com/downloads) are separate downloads. Driver setup can change audio routing. Isolate the monitors first and check the routing again afterwards.

Close competing audio applications. The following command **sends audio** only after an interactive confirmation for every pass.

```sh
rigzen audio measure reference.wav --pass "Reference" --pass "Clean loop off" --pass "Clean loop on" --execute --out session-01
```

The terminal displays the selected driver, pass label and send peak. Type the requested `ISOLATED` phrase and pass number only after checking isolation and routing. Enter cancels. Each pass uses a single 8-in/8-out 48 kHz stream. Watch the send and separate left and right return peaks on stderr. Rigzen closes the stream before the next setup prompt. It never selects a preset, changes mute or volume, sends MIDI, edits the grid or forwards the captured signal to speakers. If driver selection is ambiguous, use `--device` with one exact name listed by `rigzen audio drivers`. There is no system-default fallback.

Only host output 5 carries the stimulus. The other seven host outputs carry zeros. Only inputs 7/8 are stored. A peak of −45 dBFS or higher on host inputs 1–4 stops the send and invalidates the run. These pairs cover dry inputs and main wet taps even with Dry/Wet Swap. **Detection happens after signal arrives.** It cannot catch every route, guarantee silence or replace physical isolation. Driver errors, malformed buffers, timeouts and cancellation also leave a session incomplete. There is no automatic retry.

### External DAW capture on any platform

```sh
rigzen audio prepare reference.wav --out send.wav
rigzen audio import reference.wav --pass "Reference" --take a.wav --pass "Clean loop off" --take b.wav --pass "Clean loop on" --take c.wav --out session-02
```

Apply the same isolation and grid checks. Route the mono send file only to hardware channel 5 at unity, with no master send, panning attenuation, effects or normalization. Record stereo 7/8 without software monitoring. Export the identical time selection from the start of the leading silence through the end of the tail. Each WAV must match `total_frames` at 48 kHz, stereo, in a supported format. WAVs have a 25 MiB limit. Match `--attenuation-db` between preparation and import. Imported files are paired in argument order. Their actual stimulus, timing and routing cannot be verified from the recorded files.

## Read the result

Open `rigzen-levels.html` in the session directory for a silent report or read `report.json`. To recheck the source, send and return hashes and recompute the numbers from scratch, use `rigzen audio compare session-01`. The manifest `session.json` is written last. Use a fresh directory after a failed run. Keep all session files private.

- **Loudness** is integrated stereo LUFS over the playing window plus 250 ms for latency. The peak covers the full take including leading audio and decay. A positive difference means the second pass was louder. Ten-second section changes use fixed boundaries from the start of the DI. Listen separately before treating a small difference as meaningful.
- **Trim** suggests a reduction at the end of the signal chain. It chooses the highest common target that needs only cuts and leaves at least 3 dB of measured true-peak headroom. It never adjusts a patch. A warning or a gap over 12 LU withholds all trims. Check the route, loop mix, send and return levels, bypass, gates and expression assignments before repeating. Avoid changing amp gain to match output level.
- **Dynamics and response** include true peak (dBTP), sample peak and RMS (dBFS), loudness range for longer passages, left/right levels, mono summing loss, pre-roll background and late tail. Three overlapping bands below 250 Hz, 250 Hz–2.5 kHz and above 2.5 kHz describe the returned sound for this performance. An unavailable reading is `null` in JSON. Large differences between the clean passes isolate the whole loop path. They cannot identify a specific component by themselves.
- **Limits** include source level, sample timing and the actual processing path. Short-term loudness for range is sampled once a second. There is no automatic delay alignment. A USB-only output excludes physical output processing, monitor gain and room acoustics. A match here may still need adjustment by ear at a controlled listening level.

`rigzen inspect --audio session-01`, `summary --audio`, `mcp-config --audio` and `mcp --audio` share that same offline loader. You can supply a snapshot alongside the audio. The read-only `inspect_rig` tool sees the startup comparison and user-supplied labels. It receives no WAVs, paths or live controls. Hashes check consistency with the manifest. They cannot authenticate a session or prove preset identity, effects state or a saved change.
