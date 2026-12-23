//! The event is durable before the cache can advance. A missing or older
//! cache is recoverable by replay. A malformed cache or gap stops the run.
use super::*;
use serde::de::DeserializeOwned;

const HEADER: &str = "run.json";
const CACHE: &str = "checkpoint.json";

fn encoded(value: &impl Serialize) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(value)?;
    crate::check_size(&raw)?;
    Ok(raw)
}
fn read<T: DeserializeOwned + Serialize>(s: &impl Storage, name: &str) -> Result<T> {
    let raw = s.read(Area::Journal, name)?;
    crate::check_size(&raw)?;
    let value: T = serde_json::from_slice(&raw).context("invalid recovery record")?;
    ensure!(encoded(&value)? == raw, "noncanonical recovery record");
    Ok(value)
}
fn file(n: usize) -> String {
    format!("{n:08}.json")
}

#[derive(Serialize, Deserialize)]
pub(super) struct Header {
    format: String,
    version: u8,
    pub units: Bindings,
    pub baseline: Slots,
    pub unreadable: BTreeSet<String>,
    review_sha256: String,
    revisions: BTreeMap<String, String>,
    graph: Vec<String>,
    // The immutable root binds both the original observations and work.
    root: String,
}
impl Header {
    pub fn new(
        job: &Job,
        units: Bindings,
        baseline: Slots,
        unreadable: BTreeSet<String>,
        graph: &Graph,
    ) -> Result<Self> {
        let mut header = Self {
            format: "rigzen.simulated-restore".into(),
            version: 1,
            units,
            baseline,
            unreadable,
            review_sha256: graph.review_sha256.clone(),
            revisions: job
                .members
                .iter()
                .map(|m| (m.key().into(), m.sound.revision.0.clone()))
                .collect(),
            graph: graph.steps.iter().map(|s| s.id.clone()).collect(),
            root: String::new(),
        };
        header.root = fingerprint("restore-journal-v1", &header)?;
        Ok(header)
    }
    pub fn load(s: &impl Storage) -> Result<Self> {
        read(s, HEADER)
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
pub(super) enum Phase {
    #[default]
    Pending,
    PreflightVerified,
    IntentRecorded,
    DeliveryAttempted,
    ReadbackVerified,
    PersistenceVerified,
    Complete,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Eq)]
pub(super) struct Progress {
    pub completed: Vec<String>,
    pub phase: Phase,
    pub expected: Option<String>,
    pub created: BTreeMap<String, String>,
    pub reconciled: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Checkpoint {
    root: String,
    sequence: usize,
    head: String,
    progress: Progress,
    remaining: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Event {
    sequence: usize,
    previous: String,
    step: String,
    phase: Phase,
    evidence: Option<String>,
    reconciled: bool,
    after: String,
}

impl Progress {
    pub fn at(&self, index: usize) -> Phase {
        match index.cmp(&self.completed.len()) {
            std::cmp::Ordering::Less => Phase::Complete,
            std::cmp::Ordering::Equal => self.phase,
            std::cmp::Ordering::Greater => Phase::Pending,
        }
    }

    // A checkpoint must describe an exact prefix of this deployment and
    // contain one observation for each completed creation, in graph order.
    fn validate(&self, graph: &Graph, last: &Event) -> Result<()> {
        use Phase::*;
        let done = self.completed.len();
        let created = graph
            .steps
            .iter()
            .take(done)
            .filter(|s| s.action == Action::Create)
            .map(|s| s.id.as_str())
            .collect::<BTreeSet<_>>();
        let current = graph.steps.get(done);
        let offset = match self.phase {
            Pending => 0,
            PreflightVerified => 1,
            IntentRecorded => 2,
            DeliveryAttempted => 3,
            ReadbackVerified => 4,
            PersistenceVerified => 5,
            Complete => anyhow::bail!("invalid checkpoint state"),
        };
        let active = current.is_some_and(|s| s.action == Action::Create);
        ensure!(
            self.created.len() == created.len()
                && self
                    .created
                    .iter()
                    .all(|(key, hash)| created.contains(key.as_str()) && checksum(hash))
                && self
                    .reconciled
                    .iter()
                    .all(|id| created.contains(id.as_str())
                        || (offset >= 3 && current.is_some_and(|s| s.id == *id)))
                && self.expected.is_some() == (offset >= 2)
                && self.expected.as_deref().is_none_or(checksum)
                && (offset < 2 || active)
                && last.sequence == 2 * done + 4 * created.len() + offset,
            "invalid checkpoint history"
        );
        if self.phase == Pending {
            ensure!(
                last.phase == Complete
                    && self.completed.last() == Some(&last.step)
                    && self.created.get(&last.step) == last.evidence.as_ref(),
                "checkpoint completion mismatch"
            );
        } else {
            ensure!(
                current.is_some_and(|s| s.id == last.step)
                    && self.phase == last.phase
                    && self.expected == last.evidence,
                "checkpoint phase mismatch"
            );
        }
        Ok(())
    }

    fn advance(&mut self, graph: &Graph, event: &Event) -> Result<()> {
        use Phase::*;
        let step = graph
            .steps
            .get(self.completed.len())
            .context("event after completion")?;
        let create = step.action == Action::Create;
        let next = match self.phase {
            Pending => PreflightVerified,
            PreflightVerified if create => IntentRecorded,
            PreflightVerified => Complete,
            IntentRecorded => DeliveryAttempted,
            DeliveryAttempted => ReadbackVerified,
            ReadbackVerified => PersistenceVerified,
            PersistenceVerified => Complete,
            Complete => anyhow::bail!("invalid cursor"),
        };
        ensure!(
            event.step == step.id && event.phase == next,
            "out-of-order restore action"
        );
        if event.reconciled {
            ensure!(
                matches!(next, DeliveryAttempted | ReadbackVerified),
                "invalid reconciliation"
            );
            self.reconciled.insert(step.id.clone());
        }
        if next == IntentRecorded {
            ensure!(
                event.evidence.as_deref().is_some_and(checksum),
                "missing intent fingerprint"
            );
            self.expected.clone_from(&event.evidence);
        }
        ensure!(
            self.expected == event.evidence,
            "changed delivery or observation fingerprint"
        );
        self.phase = next;
        if next == Complete {
            if let Some(hash) = self.expected.take() {
                self.created.insert(step.id.clone(), hash);
            }
            self.completed.push(step.id.clone());
            self.phase = Pending;
        }
        Ok(())
    }
}

pub(super) struct Journal {
    pub original: Header,
    cursor: Checkpoint,
}

impl Journal {
    pub fn progress(&self) -> &Progress {
        &self.cursor.progress
    }

    pub fn open(
        store: &mut impl Storage,
        mode: Mode,
        original: Header,
        graph: &Graph,
    ) -> Result<Self> {
        let mut names = store.names(Area::Journal)?;
        if mode == Mode::Start {
            ensure!(names.is_empty(), "use a new journal for a new rehearsal");
            store.create(Area::Journal, HEADER, &encoded(&original)?)?;
        } else {
            ensure!(
                names.remove(HEADER) && store.read(Area::Journal, HEADER)? == encoded(&original)?,
                "layout, sources, profiles, receiver binding or journal changed"
            );
        }
        let mut out = Self {
            cursor: Checkpoint {
                root: original.root.clone(),
                head: original.root.clone(),
                sequence: 0,
                progress: Progress::default(),
                remaining: original.graph.clone(),
            },
            original,
        };
        let mut cached = if names.remove(CACHE) {
            Some(read::<Checkpoint>(store, CACHE)?)
        } else {
            None
        };
        ensure!(
            names.len() <= graph.steps.len() * 6
                && names.iter().enumerate().all(|(i, s)| *s == file(i + 1)),
            "missing or unexpected recovery event"
        );
        if let Some(cache) = &cached {
            ensure!(
                cache.root == out.original.root
                    && cache.sequence > 0
                    && cache.sequence <= names.len(),
                "checkpoint is outside this restore journal"
            );
            let last: Event = read(store, &file(cache.sequence))?;
            cache.progress.validate(graph, &last)?;
            let count = cache.progress.completed.len();
            ensure!(
                last.sequence == cache.sequence
                    && digest(&encoded(&last)?) == cache.head
                    && last.after
                        == fingerprint("restore-progress", &(&cache.root, &cache.progress))?
                    && out.original.graph.get(..count) == Some(&cache.progress.completed[..])
                    && out.original.graph.get(count..) == Some(&cache.remaining[..]),
                "checkpoint does not match journal or dependencies"
            );
            if mode != Mode::Audit {
                out.cursor = cached.take().context("missing checkpoint")?;
            }
        }
        for n in out.cursor.sequence + 1..=names.len() {
            let event: Event = read(store, &file(n))?;
            ensure!(
                event.sequence == n && event.previous == out.cursor.head,
                "broken recovery history"
            );
            out.cursor.progress.advance(graph, &event)?;
            ensure!(
                event.after == out.progress_hash()?,
                "restore event mismatch"
            );
            out.accept(&event, &encoded(&event)?);
            if mode == Mode::Audit
                && let Some(ref cache) = cached
                && n == cache.sequence
            {
                ensure!(&out.cursor == cache, "checkpoint replay disagrees");
            }
        }
        Ok(out)
    }

    fn progress_hash(&self) -> Result<String> {
        fingerprint(
            "restore-progress",
            &(&self.cursor.root, &self.cursor.progress),
        )
    }

    fn accept(&mut self, event: &Event, raw: &[u8]) {
        self.cursor.sequence = event.sequence;
        self.cursor.head = digest(raw);
        if event.phase == Phase::Complete {
            self.cursor.remaining.remove(0);
        }
    }

    pub fn record(
        &mut self,
        store: &mut impl Storage,
        graph: &Graph,
        phase: Phase,
        intent: Option<String>,
        reconciled: bool,
    ) -> Result<()> {
        let mut event = Event {
            sequence: self.cursor.sequence + 1,
            previous: self.cursor.head.clone(),
            step: self
                .cursor
                .remaining
                .first()
                .context("no remaining action")?
                .clone(),
            phase,
            evidence: intent.or_else(|| self.cursor.progress.expected.clone()),
            reconciled,
            after: String::new(),
        };
        self.cursor.progress.advance(graph, &event)?;
        event.after = self.progress_hash()?;
        let raw = encoded(&event)?;
        store.create(Area::Journal, &file(event.sequence), &raw)?;
        self.accept(&event, &raw);
        if self.cursor.sequence.is_multiple_of(32) {
            self.save(store)?;
        }
        Ok(())
    }

    pub fn save(&self, store: &mut impl Storage) -> Result<()> {
        if self.cursor.sequence > 0 {
            store.checkpoint(&encoded(&self.cursor)?)?;
        }
        Ok(())
    }
    pub fn head(&self) -> &str {
        &self.cursor.head
    }
}
