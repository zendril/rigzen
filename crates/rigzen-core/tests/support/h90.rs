//! Synthetic playlist, working controls and table builder shared by the CLI and core tests.
pub fn checksum(bytes: &mut [u8]) {
    bytes[5] = 0;
    bytes[5] = (0u8.wrapping_sub(bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b)))) & 127;
}

pub fn envelope(kind: u8, flags: u8, data: &[u8]) -> Vec<u8> {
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
pub struct Builder(pub Vec<u8>);
impl Builder {
    pub fn new(kind: u8, fields: usize) -> (Self, usize) {
        let mut b = Self(vec![0; 4]);
        let root = b.table(2);
        b.link(0, root);
        b.0[root + 4] = kind;
        let payload = b.table(fields);
        b.link(root + 8, payload);
        (b, payload)
    }
    pub fn append(&mut self, data: &[u8]) -> usize {
        let pos = self.0.len();
        self.0.extend(data);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        pos
    }
    pub fn put(&mut self, src: usize, value: u32) {
        self.0[src..src + 4].copy_from_slice(&value.to_le_bytes());
    }
    pub fn link(&mut self, src: usize, dest: usize) {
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
    pub fn sub(&mut self, src: usize, fields: usize) -> usize {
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
    pub fn metadata(&mut self, root: usize, id: &str) {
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

pub fn list_rows(ids: &[&str]) -> Vec<u8> {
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

pub fn current_body(marker: u8, id: &str) -> Vec<u8> {
    current_body_at(marker, id, 1)
}

pub fn current_body_at(marker: u8, id: &str, index: u32) -> Vec<u8> {
    let (mut b, p) = Builder::new(0x15, 2);
    b.put(p + 8, index);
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
    b.0
}
