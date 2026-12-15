//! All byte streams are generated from synthetic table contents.
use flate2::{Compression, write::ZlibEncoder};
use rigzen_core::h90::sysex::{ReplyBuffer, extract_saved, inspect, read_playlist, read_snapshot};
use std::io::Write;

fn checksum(bytes: &mut [u8]) {
    bytes[5] = 0;
    bytes[5] = (0u8.wrapping_sub(bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b)))) & 127;
}

fn envelope(kind: u8, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0xf0, 0x1c, 0x77, 0, flags, 0, 0, kind];
    for offset in (0..data.len() * 8).step_by(7) {
        let i = offset / 8;
        let pair = u16::from_le_bytes([data[i], data.get(i + 1).copied().unwrap_or_default()]);
        out.push(((pair >> (offset % 8)) & 127) as u8);
    }
    out.push(0xf7);
    checksum(&mut out);
    out
}
fn zip(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

struct Builder(Vec<u8>);
impl Builder {
    fn new(kind: u8, fields: usize) -> (Self, usize) {
        let mut b = Self(vec![0; 4]);
        let root = b.table(2);
        b.link(0, root);
        b.0[root + 4] = kind;
        let payload = b.table(fields);
        b.link(root + 8, payload);
        (b, payload)
    }
    fn append(&mut self, data: &[u8]) -> usize {
        let pos = self.0.len();
        self.0.extend(data);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        pos
    }
    fn put(&mut self, src: usize, value: u32) {
        self.0[src..src + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn link(&mut self, src: usize, dest: usize) {
        self.put(src, (dest - src) as u32)
    }
    fn table(&mut self, fields: usize) -> usize {
        let mut vt = vec![(4 + 2 * fields) as u16, 4 * (1 + fields as u16)];
        vt.extend((1..=fields as u16).map(|v| 4 * v));
        let start = self.append(&vt.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let pos = self.append(&vec![0; 4 * (1 + fields)]);
        self.put(pos, (pos - start) as u32);
        pos
    }
    fn sub(&mut self, src: usize, fields: usize) -> usize {
        let pos = self.table(fields);
        self.link(src, pos);
        pos
    }
    fn text(&mut self, src: usize, label: &str) {
        let pos = self.append(&(label.len() as u32).to_le_bytes());
        self.link(src, pos);
        self.append(format!("{label}\0").as_bytes());
    }
    fn vector(&mut self, src: usize, count: usize) -> usize {
        let pos = self.append(&vec![0; 4 * (count + 1)]);
        self.link(src, pos);
        self.put(pos, count as u32);
        pos + 4
    }
    fn metadata(&mut self, root: usize, id: &str) {
        let meta = self.sub(root + 4, 5);
        self.text(meta + 4, id);
        self.text(meta + 8, "Echo");
        for (i, name) in ["Room", "Default"].into_iter().enumerate() {
            let side = self.sub(meta + 16 + 4 * i, 2);
            self.text(side + 4, "mock");
            self.text(side + 8, name);
        }
    }
}

fn playlist(second: &str) -> Vec<u8> {
    list_rows(&["first", second])
}
fn list_rows(ids: &[&str]) -> Vec<u8> {
    let (mut b, p) = Builder::new(0x28, 1);
    let list = b.sub(p + 4, 4);
    b.text(list + 8, "Demo");
    let slots = b.vector(list + 16, ids.len());
    for (i, id) in ids.iter().enumerate() {
        let row = b.sub(slots + 4 * i, 6);
        b.text(row + 4, id);
        b.text(row + 8, "Echo");
        b.put(row + 24, i as u32);
    }
    envelope(0x28, 1, &b.0)
}

fn working(marker: u8) -> Vec<u8> {
    current(marker, "second")
}
fn current(marker: u8, id: &str) -> Vec<u8> {
    let (mut b, p) = Builder::new(0x15, 2);
    b.put(p + 8, 1);
    let current = b.sub(p + 4, 5);
    b.put(current + 20, marker as u32);
    b.metadata(current, id);
    let controls = b.vector(current + 8, 1);
    let control = b.sub(controls, 5);
    b.put(control + 8, 6);
    let props = b.vector(control + 16, 3);
    for (i, key) in [-65526_i32, -65531, 0].into_iter().enumerate() {
        let prop = b.sub(props + 4 * i, 3);
        b.put(prop + 4, key as u32);
        let value = b.sub(prop + 12, usize::from(key != 0));
        if key == 0 {
            // A missing float field must decode as a real zero.
            b.put(prop + 8, 1);
        } else {
            b.put(prop + 8, 2);
            b.text(value + 4, if i == 0 { "mix knob" } else { "mmix " });
        }
    }
    let mapping = b.append(&[
        1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 21, 0xb0, 21, 0, 0, 0, 0, 0, 0xff, 0xf0, 1, 2, 0, 0,
    ]);
    b.link(control + 20, mapping);
    for n in [0f32, 127., 0.125, 0.5] {
        b.append(&n.to_le_bytes());
    }
    envelope(0x15, 3, &zip(&b.0))
}

#[test]
fn snapshot_matches_identity_and_preserves_working_evidence() {
    let raw = [playlist("second"), working(1)].concat();
    let result = inspect(&raw).unwrap();
    assert!(!serde_json::to_string(&result).unwrap().contains("second"));
    let list = result.playlist.unwrap();
    assert_eq!(list.slots.len(), 2);
    let active = result.working.unwrap();
    assert_eq!(active.slot, 2);
    assert_eq!(active.edit_marker, Some(1));
    let control = &active.controls[0];
    assert_eq!(control.address, [0, 6, 0]);
    assert_eq!(control.key.as_deref(), Some("mmix"));
    assert_eq!(control.value, 0.0);
    let cc = control.midi_cc.as_ref().unwrap();
    assert_eq!(cc.number, 21);
    assert_eq!(cc.raw_endpoints, [0.125, 0.5]);
    assert!(inspect(&[playlist("wrong"), working(1)].concat()).is_err());
    assert!(inspect(&[raw.clone(), raw].concat()).is_err());
}

fn saved(id: &str) -> (Vec<u8>, Vec<u8>) {
    let (mut b, p) = Builder::new(0x2f, 1);
    let program = b.sub(p + 4, 4);
    b.metadata(program, id);
    b.sub(program + 12, 0);
    b.sub(program + 16, 0);
    b.append(b"opaque");
    let data = envelope(0x2f, 3, &zip(&b.0));
    (data, b.0[p + 4..].to_vec())
}

#[test]
fn saved_reply_preserves_opaque_native_bytes_and_empty_sides() {
    let (data, native) = saved("id");
    assert_eq!(extract_saved(&data).unwrap(), native);
    assert_eq!(inspect(&data).unwrap().saved.unwrap().name, "Echo");
    assert!(extract_saved(&working(1)).is_err());
}

#[test]
fn assembles_fragments_but_never_accepts_two_replies() {
    let list = playlist("new");
    for i in 1..list.len() {
        let mut buffer = ReplyBuffer::default();
        assert!(buffer.push(&list[..i]).unwrap().is_none());
        assert_eq!(buffer.push(&list[i..]).unwrap().unwrap(), list);
        assert!(buffer.push(&list).is_err());
    }
    let mut buffer = ReplyBuffer::default();
    assert!(buffer.push(&[list.clone(), list].concat()).is_err());
}

#[test]
fn corrupt_checksum_wrapper_and_incomplete_zlib_are_rejected() {
    let bytes = playlist("id");
    for i in [5, 8, bytes.len() - 2] {
        let mut damaged = bytes.clone();
        damaged[i] ^= 1;
        assert!(
            inspect(&damaged)
                .err()
                .unwrap()
                .to_string()
                .contains("checksum")
        );
    }
    assert!(inspect(&bytes[..bytes.len() - 1]).is_err());
    let mut mismatch = bytes.clone();
    mismatch[7] = 0x15;
    checksum(&mut mismatch);
    assert!(inspect(&mismatch).is_err());
    let body = vec![0u8; 2 * 1024 * 1024 + 1];
    let compressed = zip(&body);
    assert!(
        inspect(&envelope(0x28, 3, &compressed))
            .err()
            .unwrap()
            .to_string()
            .contains("excessive")
    );
    let mut compressed = zip(b"test");
    compressed.pop();
    assert!(
        inspect(&envelope(0x28, 3, &compressed))
            .err()
            .unwrap()
            .to_string()
            .contains("incomplete")
    );
    let pair = [zip(b"test"), zip(b"test")].concat();
    assert!(
        inspect(&envelope(0x28, 3, &pair))
            .err()
            .unwrap()
            .to_string()
            .contains("trailing")
    );
}

#[test]
fn sends_only_read_queries_and_stops_on_stale_state_or_interruption() {
    let list = playlist("second");
    let active = working(1);
    let mut received = vec![];
    let fresh = |request: &[u8]| {
        received.push(request.to_vec());
        Ok(if request[7] == 0x27 {
            list.clone()
        } else {
            active.clone()
        })
    };
    read_snapshot(fresh).unwrap();
    let queries = [0x27, 0x14].map(|kind| {
        envelope(
            kind,
            1,
            &[
                12, 0, 0, 0, 8, 0, 12, 0, 7, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, kind, 8, 0, 0, 0, 4, 0,
                4, 0, 4, 0, 0, 0,
            ],
        )
    });
    assert_eq!(received, [queries.clone(), queries].concat());
    for sequence in [
        vec![active.clone()],             // old working reply during list read
        vec![list.clone(), list.clone()], // duplicate list
        vec![list.clone(), active.clone(), playlist("other")],
        vec![list.clone(), active.clone(), list.clone(), working(0)],
    ] {
        let mut replies = sequence.into_iter();
        assert!(
            read_snapshot(|_| Ok(replies.next().expect("unexpected follow-up query"))).is_err()
        );
        assert!(replies.next().is_none());
    }
    for kind in [std::io::ErrorKind::TimedOut, std::io::ErrorKind::BrokenPipe] {
        let mut n = 0;
        let result = read_snapshot(|_| {
            n += 1;
            if n == 1 {
                Ok(list.clone())
            } else {
                Err(std::io::Error::from(kind).into())
            }
        });
        assert!(result.is_err());
        assert_eq!(n, 2);
    }
}
#[test]
fn collects_each_program_once_and_rechecks_the_snapshot() {
    let a = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let b = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
    let mut ids = [b; 99];
    ids[0] = a;
    let list = list_rows(&ids);
    let active = current(1, b);
    let (one, file1) = saved(a);
    let (two, file2) = saved(b);
    let mut rows = vec![&list, &active, &one, &two, &list, &active].into_iter();
    let mut queries = vec![];
    let report = read_playlist(|q| {
        queries.push(q.to_vec());
        Ok(rows.next().expect("unexpected request").clone())
    })
    .unwrap();
    assert!(rows.next().is_none());
    assert_eq!(
        queries.iter().map(|q| q[7]).collect::<Vec<_>>(),
        [0x27, 0x14, 0x2e, 0x2e, 0x27, 0x14]
    );
    for (query, id) in queries[2..4].iter().zip([a, b]) {
        let mut body = vec![
            12, 0, 0, 0, 8, 0, 14, 0, 7, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, 46, 12, 0, 0, 0, 0, 0, 6, 0,
            8, 0, 4, 0, 6, 0, 0, 0, 4, 0, 0, 0, 36, 0, 0, 0,
        ];
        body.extend(id.as_bytes());
        body.extend([0; 4]);
        assert_eq!(query, &envelope(0x2e, 1, &body));
    }
    assert_eq!(report.programs.len(), 99);
    assert_eq!(&*report.programs[&1], file1);
    assert_eq!(&*report.programs[&99], file2);
    assert_eq!(report.report.working.unwrap().edit_marker, Some(1));
    ids[98] = "not-an-id";
    for inputs in [
        vec![list.clone(), active.clone(), two.clone()],
        vec![list_rows(&ids), active.clone()],
        vec![list.clone(), active.clone(), one, two, list, current(0, b)],
    ] {
        let mut replies = inputs.into_iter();
        assert!(read_playlist(|_| Ok(replies.next().expect("unexpected extra query"))).is_err());
        assert!(replies.next().is_none());
    }
}
#[test]
fn editor_captures_allow_known_two_byte_message_numbers() {
    let (mut builder, payload) = Builder::new(0xe1, 1);
    builder.sub(payload + 4, 0);
    let mut extra = envelope(0x61, 1, &builder.0);
    extra[6] = 1;
    checksum(&mut extra);
    let report = inspect(&[extra, playlist("second"), working(0)].concat()).unwrap();
    assert_eq!(report.response_types, ["e1", "28", "15"]);
}
