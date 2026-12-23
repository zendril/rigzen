//! Isolated, deterministic simulation storage. Never read a receipt or a host path.
use super::*;

#[derive(Default, Clone)]
pub(super) struct Memory {
    pub data: BTreeMap<Area, BTreeMap<String, Vec<u8>>>,
    pub generations: BTreeMap<Area, u64>,
    pub writes: usize,
    #[cfg(test)]
    pub fail: Option<(Area, bool)>,
    #[cfg(test)]
    pub interrupted_cache: bool,
}
impl Memory {
    #[cfg(test)]
    pub fn replace(&mut self, area: Area) {
        self.data.remove(&area);
        *self.generations.entry(area).or_default() += 1;
    }
}
impl Storage for Memory {
    fn binding(&self, a: Area) -> Result<String> {
        fingerprint("unit", &(a, self.generations.get(&a)))
    }
    fn names(&self, a: Area) -> Result<BTreeSet<String>> {
        Ok(self
            .data
            .get(&a)
            .into_iter()
            .flat_map(|m| m.keys().cloned())
            .collect())
    }
    fn read(&self, a: Area, n: &str) -> Result<Vec<u8>> {
        self.data
            .get(&a)
            .and_then(|m| m.get(n))
            .cloned()
            .context("file missing")
    }
    fn create(&mut self, a: Area, n: &str, bytes: &[u8]) -> Result<()> {
        #[cfg(test)]
        ensure!(self.fail != Some((a, false)), "failed before publication");
        let dir = self.data.entry(a).or_default();
        ensure!(!dir.contains_key(n), "duplicate save");
        dir.insert(n.into(), bytes.into());
        if a != Area::Journal {
            self.writes += 1;
        }
        #[cfg(test)]
        ensure!(self.fail != Some((a, true)), "lost acknowledgement");
        Ok(())
    }
    fn checkpoint(&mut self, bytes: &[u8]) -> Result<()> {
        #[cfg(test)]
        ensure!(!self.interrupted_cache, "lost checkpoint write");
        self.data
            .entry(Area::Journal)
            .or_default()
            .insert("checkpoint.json".into(), bytes.into());
        Ok(())
    }
}
