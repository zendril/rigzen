//! Rigzen's offline analysis layer. Callers supply bytes, never paths or device handles.
pub mod audio;
pub mod capture;
pub mod device_profile;
pub mod diff;
pub mod firmware;
pub mod h90;
pub mod inventory;
pub mod links;
pub mod models;
pub mod monitor;
pub mod qc;
pub mod recipe;
pub mod sound;
pub mod source;
pub mod stage;
pub use qc::source::install::tone;

use anyhow::{Context, Result, ensure};
use serde::Serialize;

pub const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;

fn check_size(data: &[u8]) -> Result<()> {
    ensure!(
        !data.is_empty() && data.len() <= MAX_INPUT_BYTES,
        "expected 1 byte to 4 MiB per input"
    );
    Ok(())
}

/// Independent observations. Supplying two files does not establish a MIDI relationship.
#[derive(Serialize)]
pub struct Rig {
    #[serde(skip)]
    input_sha256: std::collections::BTreeMap<&'static str, String>,
    pub source: &'static str,
    /// Independent session. User labels never establish a preset or device identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Box<audio::Comparison>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captures: Option<capture::Evidence>,
    #[serde(serialize_with = "qc::inspect")]
    pub qc: Option<qc::Snapshot>,
    #[serde(serialize_with = "h90::inspect")]
    pub h90: Option<h90::Program>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h90_comparison: Option<h90::comparison::Comparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sysex: Option<h90::sysex::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hid: Option<qc::wire::Report>,
}

impl Rig {
    pub fn audio_only(report: audio::Comparison) -> Self {
        Self {
            source: "audio_session",
            audio: Some(Box::new(report)),
            captures: None,
            input_sha256: Default::default(),
            qc: None,
            h90: None,
            h90_comparison: None,
            sysex: None,
            hid: None,
        }
    }

    pub fn inspect(qc: Option<&[u8]>, h90: Option<&[u8]>) -> Result<Self> {
        Self::from_files(qc, h90, None, None)
    }

    pub fn from_files(
        qc: Option<&[u8]>,
        h90: Option<&[u8]>,
        sysex: Option<&[u8]>,
        hid: Option<&[u8]>,
    ) -> Result<Self> {
        ensure!(
            qc.is_some() || h90.is_some() || sysex.is_some() || hid.is_some(),
            "provide --qc, --h90, --sysex, --hid or --demo"
        );
        let program = h90
            .map(h90::parse)
            .transpose()
            .context("invalid H90 program")?;
        let reply = sysex
            .map(h90::sysex::inspect)
            .transpose()
            .context("invalid H90 SysEx")?;
        Ok(Self {
            source: "offline_exports",
            audio: None,
            captures: None,
            input_sha256: [("qc", qc), ("h90", h90), ("sysex", sysex), ("hid", hid)]
                .into_iter()
                .filter_map(|(kind, bytes)| Some((kind, digest(bytes?))))
                .collect(),
            h90_comparison: h90::comparison::from_inputs(program.as_ref(), reply.as_ref()),
            sysex: reply,
            hid: hid
                .map(qc::wire::inspect)
                .transpose()
                .context("invalid QC HID capture")?,
            qc: qc
                .map(qc::parse)
                .transpose()
                .context("invalid QC snapshot")?,
            h90: program,
        })
    }

    /// A compact inventory for choosing a block, without the per-control tables.
    pub fn summary(&self) -> serde_json::Value {
        use serde_json::json;
        let qc = self.qc.as_ref().map(|q| {
            let blocks = q
                .models
                .iter()
                .map(|(address, id)| {
                    let mut block =
                        json!({"address":address, "model":id, "name":q.model_names.get(address)});
                    if let Some(flags) = q.scene_controls.get(&format!("{address}.bypass")) {
                        block["bypassed_in"] = json!(
                            flags
                                .iter()
                                .enumerate()
                                .filter(|(_, v)| v.as_bool() == Some(true))
                                .map(|(i, _)| (b'A' + i as u8) as char)
                                .collect::<Vec<_>>()
                        );
                    }
                    block
                })
                .collect::<Vec<_>>();
            json!({"name":q.name,"firmware":q.firmware,"active_scene":q.active_scene,
                "default_scene":q.default_scene, "scenes":q.scenes, "blocks":blocks,
                "schema_1":q.coverage(None)})
        });
        let h90=self.h90.as_ref().map(|p|json!({"name":p.name, "preset_labels":p.preset_labels, "coverage":p.scope(None),
            "algorithms":p.algorithm_data.iter().map(|(side,alg)|json!({"side":side,"algorithm":alg.get("algorithm_name"),"version":alg.get("version")})).collect::<Vec<_>>() }));
        let sysex=self.sysex.as_ref().map(|s|json!({
            "replies":s.response_types.len(),
            "working":s.working.as_ref().map(|w|json!({"name":w.name,"slot":w.slot,"edit_marker":w.edit_marker})),
            "playlist":s.playlist.as_ref().map(|p|json!({"name":p.name,"slots":p.slots.len()})),
            "saved":s.saved.as_ref().map(|p|&p.name)
        }));
        let hid = self
            .hid
            .as_ref()
            .map(|h| json!({"reports":h.reports,"messages":h.messages.len()}));
        let mut summary = json!({"source":self.source,"qc":qc,"h90":h90,"sysex":sysex,"hid":hid});
        if let Some(captures) = &self.captures {
            summary["captures"] = json!(captures);
        }
        if let Some(comparison) = &self.h90_comparison {
            summary["h90_comparison"] = json!(comparison);
        }
        if let Some(report) = &self.audio {
            summary["audio"] = report.summary();
        }
        summary
    }

    pub fn demo() -> Self {
        Self {
            source: "synthetic_demo",
            audio: None,
            captures: None,
            input_sha256: Default::default(),
            qc: Some(qc::demo()),
            h90: None,
            h90_comparison: None,
            sysex: None,
            hid: None,
        }
    }

    pub fn compare(&self, from: &str, to: &str) -> Result<qc::Comparison<'_>> {
        self.qc
            .as_ref()
            .context("scene comparison requires --qc or --demo")?
            .compare(from, to)
    }
}

pub fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    digest_hex(Sha256::digest(bytes))
}

fn digest_hex(bytes: sha2::digest::Output<sha2::Sha256>) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for octet in bytes {
        write!(hex, "{octet:02x}").expect("writing to a String");
    }
    hex
}
