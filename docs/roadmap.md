# Roadmap

The [v0.1.0 prerelease](https://github.com/zendril/rigzen/releases/tag/v0.1.0) supports offline tone planning and experimental device reads. It cannot write to a device.

## Next up

Make it possible to draft a tone from a verified pair of captures without accidentally editing a shared H90 program. Keep the same checks in the CLI and MCP.

- [ ] Load verified QC and H90 capture folders directly. Check each saved H90 program's internal ID against its playlist entry, even if two programs have the same name.
- [ ] Show which QC scenes and H90 slots share a program. Distinguish unsaved working settings from saved settings and flag missing evidence.
- [ ] Add private rig profiles for device references, MIDI mappings and protected destinations. Check all shared dependencies before proposing live edits. Bind each plan to the exact inputs and flag changes since capture.

## Device changes and recovery

- [ ] Require an approved plan bound to fresh device state and destination checks. Stop on selection changes, ambiguous responses and partial writes.
- [ ] Validate independent readback and recovery on disposable destinations. Keep staged changes distinct from saved state. Do not expose device writes through MCP before these checks pass.

## Offline analysis and planning

- [x] Read Quad Cortex diagnostic JSON and raw CorOS 4.1 presets. Report routing fields, typed values, scene assignments, bypass and MIDI.
- [x] Show selected QC control names, units and conversions. Preserve unknown values in the inspection report.
- [x] Decode H90 program exports and recorded H90 SysEx and QC HID traffic under size limits. Reject malformed or incomplete captures.
- [x] Compare QC scenes and pairs of files. Distinguish a byte change from a change to a decoded field.
- [x] Group potential shared H90 programs by identity using supplied QC exports and an explicit MIDI mapping.
- [x] Generate versioned YAML, validate control addresses and preview manual edits, conflicts and already applied changes.
- [x] Render reviewed local H90 files for Room, Spring and Rotary + Spring v3 layouts. Check readback and preserve unedited data.
- [x] Share inspection, scene comparison, link analysis, draft and plan logic across the CLI and local read-only MCP tools.

## Device reads

- [x] Isolate HID and MIDI transports. Test fragmentation, disconnections, stale replies, changing state and overflow with synthetic data.
- [x] Add explicit discovery and inspection commands for Windows and macOS. Keep ordinary startup, builds, tests and MCP offline.
- [x] Implement repeated state checks, working captures, saved H90 playlist extraction and SHA-256 verification of local files.
- [x] Validate the Windows [QC reader](qc-usb.md) on a full-size unit running CorOS 4.1.0.
- [x] Validate Windows [H90 discovery and readback](h90.md) including current state and saved playlist files.
- [ ] Repeat both physical passes on macOS, including exact MIDI port names and HID exclusivity.
- [ ] Observe existing unsaved edits on each device and verify that read-only sessions leave them intact.
- [ ] Establish independent QC saved-file evidence without discarding working edits. Keep unknowns explicit.

## Distribution

- [x] Provide a [release workflow](build.md) with platform-specific archives, third-party notices, SHA-256 verification and draft preparation.
- [x] Publish v0.1.0 and verify the five public downloads against the build outputs and SHA-256 manifest.
- [ ] Choose a project license.
- [ ] Arrange signing and macOS notarization for stable releases.

Keep personal recipes in separate private version control and native backups in private storage. Offline checks cannot establish hardware compatibility, editor import behavior, DSP sound, phase, latency or perceived volume.
