//! The same typed stage accessors drive counts and CLI/MCP filters.
use super::*;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Recovery {
    pub portable: State,
    pub reconstruct: State,
    pub reopen: State,
    pub deploy: State,
    pub replacement: State,
}

impl Recovery {
    pub const NA: Self = Self {
        portable: NotApplicable,
        reconstruct: NotApplicable,
        reopen: NotApplicable,
        deploy: NotApplicable,
        replacement: NotApplicable,
    };
}

type Accessor = (&'static str, fn(Stages) -> State);
const STANDARD: [Accessor; 8] = [
    ("discover", |s| s.discover),
    ("understand", |s| s.understand),
    ("author", |s| s.author),
    ("live", |s| s.live),
    ("scene", |s| s.scene),
    ("reverse", |s| s.reverse),
    ("save", |s| s.save),
    ("recall", |s| s.recall),
];
const RECOVERY: [Accessor; 5] = [
    ("portable", |s| s.recovery.unwrap_or(Recovery::NA).portable),
    ("reconstruct", |s| {
        s.recovery.unwrap_or(Recovery::NA).reconstruct
    }),
    ("reopen", |s| s.recovery.unwrap_or(Recovery::NA).reopen),
    ("deploy", |s| s.recovery.unwrap_or(Recovery::NA).deploy),
    ("replacement", |s| {
        s.recovery.unwrap_or(Recovery::NA).replacement
    }),
];

pub(super) fn stages(layout: bool) -> impl Iterator<Item = Accessor> {
    STANDARD
        .into_iter()
        .chain(RECOVERY.into_iter().filter(move |_| layout))
}

pub(super) fn names(layout: bool) -> Vec<&'static str> {
    stages(layout).map(|(name, _)| name).collect()
}

pub(super) struct Filter {
    stage: Option<fn(Stages) -> State>,
    state: Option<State>,
    term: Option<String>,
}

impl Query<'_> {
    pub(super) fn filter(&self, layout: bool) -> Result<Filter> {
        let stage = self
            .stage
            .map(|name| {
                stages(layout)
                    .find(|(key, _)| *key == name)
                    .map(|(_, read)| read)
                    .context("unknown stage")
            })
            .transpose()?;
        let state = self
            .state
            .map(|s| -> Result<State> {
                ensure!(stage.is_some(), "choose a stage and valid state");
                serde_json::from_value(Value::String(s.to_owned()))
                    .context("choose a stage and valid state")
            })
            .transpose()?;
        ensure!(
            self.search.is_none_or(|s| !s.trim().is_empty()
                && s.len() <= 128
                && !s.chars().any(char::is_control)),
            "use 1 to 128 search bytes"
        );
        Ok(Filter {
            stage,
            state,
            term: self.search.map(|s| s.trim().to_lowercase()),
        })
    }
}

impl Filter {
    pub fn matches(&self, row: &Row, stages: Stages) -> bool {
        if self
            .term
            .as_ref()
            .is_some_and(|term| !row.search.contains(term))
        {
            return false;
        }
        self.stage.is_none_or(|stage| {
            let actual = stage(stages);
            self.state
                .map_or(actual != NotApplicable, |expected| expected == actual)
        })
    }
}
