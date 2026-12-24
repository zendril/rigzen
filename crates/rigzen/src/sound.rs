//! A single process holds the conversation. Both front ends deserialize
//! the same arguments and use the same state machine in rigzen-core.
use anyhow::{Result, ensure};
use rigzen_core::{MAX_INPUT_BYTES, sound::session::Session, source::Adjustment};
use rmcp::schemars;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::PathBuf,
};

mod assistant;
mod library;
mod live;
type Conversation = Session<library::Directory>;

#[derive(clap::Args)]
pub(crate) struct Inputs {
    /// Existing private directory containing <key>.yaml or <key>.json.
    #[arg(long)]
    library: PathBuf,
    /// Allow separately previewed library updates during this session.
    #[arg(long)]
    allow_library_write: bool,
    /// Permit supported H90 routing adjustments in the simulation.
    #[arg(long)]
    allow_routing: bool,
    /// Authorization lifetime in seconds, at most one day.
    #[arg(long, default_value_t = 3600)]
    ttl_seconds: u64,
    /// Serve MCP over stdio instead of reading one JSON request per line.
    #[arg(long)]
    mcp: bool,
    #[command(flatten)]
    live: live::Options,
}

impl Inputs {
    pub(crate) fn run(self) -> Result<()> {
        let session = Session::new(
            library::Directory::open(&self.library)?,
            self.ttl_seconds,
            self.allow_library_write,
            self.allow_routing,
        )?;
        let mut session = self.live.attach(session, self.ttl_seconds)?;
        if self.mcp {
            return assistant::serve(session, self.allow_library_write);
        }
        let mut input = io::stdin().lock();
        let mut output = io::stdout().lock();
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = input
                .by_ref()
                .take((MAX_INPUT_BYTES + 1) as u64)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(());
            }
            ensure!(n <= MAX_INPUT_BYTES, "oversized sound request");
            let reply = rigzen_core::device_profile::strict_json(&line)
                .and_then(|v| Ok(serde_json::from_value::<Request>(v)?))
                .and_then(|request| request.run(&mut session))
                .unwrap_or_else(|error| failure(&session, error));
            serde_json::to_writer(&mut output, &reply)?;
            writeln!(output)?;
            output.flush()?;
        }
    }
}

fn failure(session: &Conversation, error: anyhow::Error) -> Value {
    json!({"error":format!("{error:#}"),"status":session.status()})
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Discover {
    /// qc or h90
    device: String,
    model: Option<u32>,
    algorithm: Option<String>,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Open {
    /// Lowercase library key without an extension.
    key: String,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Create {
    key: String,
    /// A YAML or JSON definition. Use sound_discover for examples.
    definition: String,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Edit {
    /// QC grid address, H90 side A or B, or H90 layout for routing.
    at: String,
    control: String,
    /// Display value in the model's units.
    value: Value,
    scene: Option<char>,
}
impl From<Edit> for Adjustment {
    fn from(e: Edit) -> Self {
        Self {
            at: e.at,
            control: e.control,
            value: e.value,
            scene: e.scene,
        }
    }
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Adjust {
    changes: Vec<Edit>,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Refresh {
    #[serde(default)]
    adopt_manual: bool,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Audition {
    preview_id: String,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Accept {
    audition_id: String,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Save {
    save_preview_id: String,
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", content = "args", deny_unknown_fields)]
enum Request {
    #[serde(rename = "sound_status")]
    Status(Empty),
    #[serde(rename = "sound_discover")]
    Discover(Discover),
    #[serde(rename = "sound_open")]
    Open(Open),
    #[serde(rename = "sound_create")]
    Create(Create),
    #[serde(rename = "sound_dependencies")]
    Dependencies(Empty),
    #[serde(rename = "sound_adjust")]
    Adjust(Adjust),
    #[serde(rename = "sound_preview")]
    Preview(Empty),
    #[serde(rename = "sound_audition")]
    Audition(Audition),
    #[serde(rename = "sound_live_preview")]
    LivePreview(Empty),
    #[serde(rename = "sound_live_apply")]
    LiveApply(Audition),
    #[serde(rename = "sound_live_accept")]
    LiveAccept(Accept),
    #[serde(rename = "sound_simulate_turn")]
    SimulateTurn(Edit),
    #[serde(rename = "sound_refresh")]
    Refresh(Refresh),
    #[serde(rename = "sound_accept")]
    Accept(Accept),
    #[serde(rename = "sound_save_preview")]
    SavePreview(Empty),
    #[serde(rename = "sound_save")]
    Save(Save),
    #[serde(rename = "sound_recall")]
    Recall(Empty),
    #[serde(rename = "sound_close")]
    Close(Empty),
}

impl Request {
    fn run(self, s: &mut Conversation) -> Result<Value> {
        match self {
            Self::Status(_) => Ok(s.status()),
            Self::Discover(a) => s.discover(a.device.as_str(), a.model, a.algorithm.as_deref()),
            Self::Open(a) => s.open(&a.key),
            Self::Create(a) => s.create(&a.key, a.definition.as_bytes()),
            Self::Dependencies(_) => s.dependencies(),
            Self::Adjust(a) => s.adjust(
                &a.changes
                    .into_iter()
                    .map(Adjustment::from)
                    .collect::<Vec<_>>(),
            ),
            Self::Preview(_) => s.preview(),
            Self::Audition(a) => s.audition(&a.preview_id),
            Self::LivePreview(_) => s.live_preview(),
            Self::LiveApply(a) => s.live_apply(&a.preview_id),
            Self::LiveAccept(a) => s.live_accept(&a.audition_id),
            Self::SimulateTurn(a) => s.simulate_turn(a.into()),
            Self::Refresh(a) => s.refresh(a.adopt_manual),
            Self::Accept(a) => s.accept(&a.audition_id),
            Self::SavePreview(_) => s.save_preview(),
            Self::Save(a) => s.save(&a.save_preview_id),
            Self::Recall(_) => s.recall(),
            Self::Close(_) => Ok(s.close()),
        }
    }
}
