# Quad Cortex inspection

## Offline recordings

```sh
rigzen inspect --hid ../private/session.hid
```

The input is a contiguous stream of 129-byte HID reports. Each report has a direction byte (1 from the device, 2 to it), a length from 1 through 126, a flags byte, and padded payload. USB packet captures with extra headers must be converted separately.

The reader assembles the two directions independently. It reports completed messages in completion order with command numbers, known command names, compression and decoded payload sizes. Unknown command numbers remain visible. The report does not contain payloads or device identifiers. It cannot verify integrity from the trailing QC hash, detect every lost middle report or prove that a command succeeded.

The reader rejects missing boundaries, invalid flags, unfinished messages, invalid gzip data, concatenated gzip members and excessive expansion. A recording may contain at most 4 MiB on input, 4 MiB of decoded payloads in total and 4,096 messages.

## Experimental USB read

The Windows reader has been tested on a full-size Quad Cortex running CorOS 4.1.0. Hardware checks on macOS, other firmware versions and unsaved edits remain open.

Close Cortex Control and other QC clients. Connect one full-size QC. Start on an occupied local user preset. Keep the selection, scene and controls unchanged while reading. Avoid changing presets to prepare for a test if that would discard working edits.

```sh
rigzen devices
rigzen read qc
```

The first command counts candidate HID interfaces and MIDI endpoints. The second opens one QC interface exclusively, begins a session and prints a JSON report. To write a private capture instead of repeating the live read, use the following form for that second command. Choose a new directory under an existing private parent.

```sh
rigzen read qc --out ../private/qc-check
rigzen verify ../private/qc-check
rigzen inspect --qc ../private/qc-check/working.pb
```

The capture includes `working.pb`, `report.json` and `manifest.json`. The working grid can include unsaved edits and private metadata. The report includes the current user setlist name, 256 directory records with preset names and the active zero-based position. Directory keys, serial numbers and cloud IDs are omitted from that summary. A successful archive verification checks local files only. These files do not restore a device.

### What the session does

- Filter by USB vendor `152a`, product `880a` and interface 5. Windows also requires the `MI_05` token on the enumerated HID path. Collapse duplicate usage entries for the same HID path. Never choose between distinct matching paths by enumeration order. Discovery may omit a busy device.
- Request exclusive I/O using overlapped Windows access with sharing disabled or macOS HID exclusive mode. Stop if the first 1.5 seconds contain input from a previous or competing session.
- Start the heartbeat and read the device version. Require the expected model, firmware and serial evidence. Announce compatibility and require a positive reply matching the announcement ID before connecting.
- Read the model catalog once to start the state stream. On the tested unit, omitting this step left the position query unanswered. The reader checks for a nonempty catalog payload and discards it. Verify identity again after startup and before exit.
- Read the current pointer, scene and dirty flag around two matching working-preset reads and two matching directory reads. The wire command named `RecallPreset` uses only the READ action, without a destination. Rigzen does not select a preset, switch scenes, edit parameters, save, or reset communication buffers.
- Require matching request IDs on every position, scene, dirty flag, directory and working preset read. CorOS 4.1.0 answers the firmware identity and catalog queries with untagged UPDATE messages. Rigzen accepts untagged responses only for those two queries. Ignore bare READ acknowledgements. Refuse unsupported folders, incomplete directories, ambiguous indices, a duplicated selected key or mismatching working and directory names.
- End an established session when the transport is still healthy, then release the handle. No automatic reopen or request resends.

A clean dirty flag and matching directory reads still do not establish byte equality with a saved file. Directory and working-preset observations are sampled separately.

### Input buffering

A dedicated I/O loop continuously drains reports while the protocol thread checks directory and preset messages. Overflow of the bounded 8,192-report queue discards the entire snapshot. On Windows, the same pending overlapped read survives heartbeat timeouts and remains active during writes. Windows reports must contain exactly 129 bytes.

On macOS, one owner serializes reads with synchronous HID writes. The native HID callback continues buffering during a write. Short callbacks are padded only when the device report ID, header and entire declared payload are present. Rigzen cannot detect every fragment dropped by an OS driver or by HIDAPI before it reaches the application queue.

### If a read fails

A timeout can mean incompatible firmware, a stale session, missing fragments, or an unverified handshake requirement. Windows write error 31 and the corresponding macOS status `0xe0005000` have uncertain delivery. A query still needs its own matching reply. Other I/O failures stop the read. Do not assume a timeout implies any preset change.

Before reporting an issue, record the host OS, QC model, firmware and failing stage. Keep preset data, device identifiers, paths and raw captures private.

Rigzen implements a limited reader in Rust. Its tests replay synthetic reports, including stale replies, disconnections, changing selections, directory conflicts and malformed captures.
