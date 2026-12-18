//! Catalog drafts store the player's overrides offline. A separate isolated
//! verification plan can inspect a serial draft. Standalone YAML must pass
//! every reviewed registry check with exactly the same settings.
use super::*;
use crate::qc::Catalog;

#[derive(Clone)]
pub struct Draft {
    pub(super) doc: Document,
    signal: Vec<Value>,
    pub(super) library: Option<String>,
}

fn bypass(value: &Value, scenes: bool) -> bool {
    value.is_boolean()
        || (scenes
            && value.as_object().is_some_and(|map| {
                !map.is_empty()
                    && map
                        .iter()
                        .all(|(k, v)| matches!(k.as_bytes(), [b'A'..=b'H']) && v.is_boolean())
            }))
}

fn active(block: &Block, scene: char) -> bool {
    block
        .bypass
        .as_ref()
        .and_then(|v| v.as_bool().or_else(|| v[scene.to_string()].as_bool()))
        != Some(true)
}

type IsolatedBlocks = BTreeMap<u8, (u32, Controls, Option<bool>, Vec<String>)>;

impl Draft {
    pub(in crate::qc) fn isolated_settings(&self) -> Result<IsolatedBlocks> {
        ensure!(
            self.doc.parallel.is_none() && self.doc.lanes.is_empty() && self.doc.scenes.is_empty(),
            "use serial blocks without lanes or scenes for this operation"
        );
        self.doc
            .blocks
            .iter()
            .map(|(at, b)| {
                let (row, col) = grid_address(at)?;
                ensure!(
                    row == 0
                        && b.bypass.as_ref().is_none_or(Value::is_boolean)
                        && b.latch.is_none(),
                    "use row 1 without scenes or latch assignments for this operation"
                );
                Ok((
                    col.try_into()?,
                    (
                        b.id,
                        b.controls.clone(),
                        b.bypass.as_ref().and_then(Value::as_bool),
                        b.assets.clone(),
                    ),
                ))
            })
            .collect()
    }

    pub fn parse(bytes: &[u8], catalog: &Catalog) -> Result<Self> {
        let mut draft = Self::parse_stored(bytes, catalog)?;
        parameters::canonicalize(&mut draft.doc);
        Ok(draft)
    }

    // Validate a checkpoint against the catalog before interpreting its
    // numbers. Its digest covers the original integer/decimal representation.
    fn parse_stored(bytes: &[u8], catalog: &Catalog) -> Result<Self> {
        let mut signal = vec![];
        let mut doc = Document::validate(bytes, |at, b| {
            let spec = catalog.spec(b.id)?;
            ensure!(spec.role == Role::Cell, "{} is not a QC grid cell", b.id);
            ensure!(
                b.model.as_deref().is_none_or(|s| s == spec.name),
                "model {} at {at} is {}",
                b.id,
                spec.name
            );
            b.model = Some(spec.name.to_owned());
            ensure!(
                b.latch.is_none(),
                "a catalog draft cannot bind a footswitch"
            );
            ensure!(
                b.bypass
                    .as_ref()
                    .is_none_or(|v| bypass(v, !spec.generated() && models::bypass(b.id).is_some())),
                "unsupported bypass value or scene assignment at {at}"
            );
            let mut row = json!({"at":at,"id":b.id,"model":spec.name,"plugin_dependencies":spec.plugins,
                "catalog_derived":spec.generated()});
            let count = spec.assets.as_ref().map_or(0, |a| a.count);
            ensure!(
                b.assets.len() == count && b.assets.iter().all(|s| mics::name(s)),
                "{at} needs {count} asset names without paths"
            );
            if let Some(assets) = spec.assets.as_ref() {
                row["required_assets"] = json!(assets);
                row["assets"] = json!(b.assets);
                if let Some(library) = catalog.library() {
                    library.resolve(b.id, &b.assets)?;
                    row["library_match"] = true.into();
                    row["library_sha256"] = json!(library.sha256);
                }
            }
            if spec.category == 13 {
                row["external_io_required"] = true.into();
            }
            if spec.generated() {
                row["estimated_positions"] = spec.bind(at, &mut b.controls)?;
            } else {
                ensure!(
                    b.controls
                        .keys()
                        .all(|key| mics::selector(b.id, key).is_none()),
                    "microphone selection requires a verified menu outside catalog drafts"
                );
                conditions::bind(at, b)?;
                verify_controls(at, b.id, &b.controls)?;
            }
            signal.push(row);
            Ok(())
        })?;
        ensure!(
            doc.catalog_sha256
                .as_deref()
                .is_none_or(|s| s == catalog.draft_sha()),
            "different QC catalog for this tone"
        );
        doc.catalog_sha256 = Some(catalog.draft_sha().to_owned());
        for (s, label) in &doc.scenes {
            ensure!(
                SCENES.contains(s) && label.len() <= 32 && !label.chars().any(char::is_control),
                "invalid QC scene or label"
            );
        }
        let linked = doc.blocks.keys().any(|s| s.starts_with("R3"));
        for at in doc.lanes.keys() {
            catalog.spec(lane(at, linked, doc.parallel.is_some())?)?;
        }
        if let Some(p) = doc.parallel {
            for s in SCENES {
                for row in [3, 4] {
                    ensure!(
                        (p.split..=p.merge).any(|i| doc
                            .blocks
                            .get(&format!("R{row}C{i}"))
                            .is_some_and(|b| active(b, s))),
                        "parallel branch on row {row} is bypassed in scene {s}"
                    );
                }
            }
        }
        let library = catalog
            .library()
            .filter(|_| doc.blocks.values().any(|b| !b.assets.is_empty()))
            .map(|library| library.sha256.clone());
        Ok(Self {
            doc,
            signal,
            library,
        })
    }

    fn route(&self) -> &'static str {
        if self.doc.parallel.is_some() {
            "linked_parallel"
        } else if self.doc.blocks.keys().any(|s| s.starts_with("R3")) {
            "linked_serial"
        } else {
            "single_row"
        }
    }

    pub fn revise(
        &self,
        catalog: &Catalog,
        at: &str,
        key: &str,
        scene: Option<char>,
        value: Value,
    ) -> Result<Self> {
        self.revise_many(
            catalog,
            &[crate::source::Adjustment {
                at: at.into(),
                control: key.into(),
                scene,
                value,
            }],
        )
    }

    pub fn revise_many(
        &self,
        catalog: &Catalog,
        edits: &[crate::source::Adjustment],
    ) -> Result<Self> {
        let next = self.doc.edited(edits, catalog.library().is_some())?;
        Self::parse(&serde_json::to_vec(&next)?, catalog)
    }

    pub fn id(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&self.doc)?))
    }

    pub fn yaml(&self) -> Result<String> {
        let yaml = serde_saphyr::to_string(&self.doc)?;
        let decoded: Document = crate::source::change_document(yaml.as_bytes())?;
        ensure!(
            serde_json::to_vec(&decoded)? == serde_json::to_vec(&self.doc)?,
            "lossy catalog tone YAML conversion"
        );
        Ok(yaml)
    }

    /// Revalidate the entire document without relying on catalog permissions.
    /// Only the draft fingerprint may disappear. No partial definition,
    /// session, approval, or device-capable object crosses this boundary.
    pub fn reviewed_definition(&self) -> Result<Value> {
        let blocked = self
            .signal
            .iter()
            .filter(|row| row["catalog_derived"] != false || row.get("required_assets").is_some())
            .map(|row| {
                format!(
                    "{} (model {})",
                    row["at"].as_str().unwrap_or("?"),
                    row["id"]
                )
            })
            .collect::<Vec<_>>();
        ensure!(
            blocked.is_empty(),
            "catalog-only blocks or asset dependencies at {}. Keep the draft offline or replace them in the definition",
            blocked.join(", ")
        );
        let mut expected = self.comparable();
        ensure!(
            expected.catalog_sha256.take().is_some(),
            "missing verified draft fingerprint"
        );
        let reviewed = Tone::parse(&serde_json::to_vec(&expected)?)
            .context("the complete draft must pass reviewed QC validation")?;
        reviewed.require_device_controls()?;
        let yaml = reviewed.yaml()?;
        let decoded = Tone::parse(yaml.as_bytes())?;
        ensure!(
            reviewed.0 == expected && decoded.0 == expected && decoded.routing() == self.route(),
            "standalone QC validation would change the draft"
        );
        let mut report = decoded.check()?;
        report["mode"] = "reviewed_definition".into();
        report["source_definition_id"] = self.id()?.into();
        report["source_catalog_sha256"] = json!(self.doc.catalog_sha256);
        report["yaml"] = yaml.into();
        report["device_write_allowed"] = false.into();
        report["hardware_verified"] = false.into();
        report["licenses_confirmed"] = false.into();
        report["requires_new_preview"] = true.into();
        Ok(report)
    }

    pub fn check(&self) -> Result<Value> {
        Ok(
            json!({"format":"rigzen.tone.check","valid":true,"definition_id":self.id()?,
            "name":self.doc.name,"firmware":crate::firmware::COROS,"catalog_sha256":self.doc.catalog_sha256,
            "mode":"catalog_draft","routing":self.route(),"signal_chain":self.signal,
            "device_access":false,"device_write_allowed":false,"target_checked":false,
            "licenses_confirmed":false,"dsp_capacity_confirmed":false,"installed_assets_verified":false,
            "defaults":"inherited_unknown","native_encoding_verified":false}),
        )
    }

    // Compare musical intent without rewriting an older checkpoint or
    // changing the digest required for its separate save.
    fn comparable(&self) -> Document {
        let mut doc = self.doc.clone();
        parameters::canonicalize(&mut doc);
        doc
    }

    fn settings(doc: &Document) -> BTreeMap<(&str, &str), Value> {
        let mut values = BTreeMap::new();
        for (at, b) in &doc.blocks {
            if !b.assets.is_empty() {
                values.insert((at.as_str(), "assets"), json!(b.assets));
            }
            if let Some(v) = &b.bypass {
                values.insert((at.as_str(), "bypass"), v.clone());
            }
            for (k, v) in &b.controls {
                values.insert((at.as_str(), k.as_str()), v.clone());
            }
        }
        for (at, controls) in &doc.lanes {
            for (k, v) in controls {
                values.insert((at.as_str(), k.as_str()), v.clone());
            }
        }
        values
    }
}

#[derive(Default)]
pub struct DraftGrid {
    current: Option<Draft>,
    revision: u32,
    saved: bool,
}

impl DraftGrid {
    pub fn current(&self) -> Result<&Draft> {
        self.current.as_ref().context("apply a tone first")
    }

    pub fn preview(&self, next: &Draft) -> Result<Value> {
        ensure!(!self.saved, "this catalog draft was saved and closed");
        let mut report = next.check()?;
        if let Some(old) = &self.current {
            ensure!(
                old.doc.catalog_sha256 == next.doc.catalog_sha256,
                "different QC catalog for this simulation"
            );
            ensure!(
                old.library.is_none() || old.library == next.library,
                "different QC library for this simulation"
            );
            ensure!(
                old.route() == next.route()
                    && old.doc.parallel == next.doc.parallel
                    && old
                        .doc
                        .blocks
                        .iter()
                        .all(|(at, b)| next
                            .doc
                            .blocks
                            .get(at)
                            .is_some_and(|n| n.id == b.id
                                && (n.assets == b.assets || next.library.is_some()))),
                "keep the same routing and existing model positions. File changes require a compatible local library"
            );
        }
        let placements = next
            .signal
            .iter()
            .filter(|b| {
                self.current
                    .as_ref()
                    .is_none_or(|old| !old.doc.blocks.contains_key(b["at"].as_str().unwrap()))
            })
            .collect::<Vec<_>>();
        let previous = self.current.as_ref().map(Draft::comparable);
        let proposed = next.comparable();
        let before = previous.as_ref().map(Draft::settings).unwrap_or_default();
        let after = Draft::settings(&proposed);
        let keys = before
            .keys()
            .chain(after.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        let changes = keys.into_iter()
            .filter(|key| before.get(key) != after.get(key))
            .map(|key| {
                json!({"at":key.0,"control":key.1,"before":before.get(&key),"after":after.get(&key)})
            }).collect::<Vec<_>>();
        report["format"] = "rigzen.tone.preview".into();
        report["revision"] = self.revision.into();
        report["base_definition_id"] = json!(self.current.as_ref().map(Draft::id).transpose()?);
        if previous.as_ref() == Some(&proposed) {
            report["definition_id"] = report["base_definition_id"].clone();
        }
        report["placement"] = json!(placements);
        report["insertions"] = placements.len().into();
        report["changes"] = json!(changes);
        report["change_count"] = changes.len().into();
        report["scenes"] = json!(next.doc.scenes);
        report["parallel"] = json!(next.doc.parallel);
        report["can_apply"] = true.into();
        report["request_count"] = 0.into();
        report["preview_id"] = digest(&serde_json::to_vec(&report)?).into();
        Ok(report)
    }

    pub fn apply(&mut self, next: &Draft, expected: Option<&str>) -> Result<Value> {
        let mut report = self.preview(next)?;
        ensure!(
            expected.is_none_or(|id| report["preview_id"] == id),
            "stale tone preview"
        );
        if report["base_definition_id"] != report["definition_id"] {
            self.revision = self
                .revision
                .checked_add(1)
                .context("too many tone revisions")?;
            self.current = Some(next.clone());
        }
        report["format"] = "rigzen.tone.applied".into();
        report["revision"] = self.revision.into();
        report["saved"] = false.into();
        Ok(report)
    }

    pub fn save(&mut self, next: &Draft, catalog: &Catalog) -> Result<Value> {
        let current = self.current()?;
        ensure!(
            !self.saved
                && current.library == next.library
                && current.comparable() == next.comparable(),
            "apply this exact draft first, and save only once"
        );
        let id = current.id()?;
        let recalled = Draft::parse_stored(current.yaml()?.as_bytes(), catalog)?;
        ensure!(
            recalled.id()? == id && recalled.library == current.library,
            "draft recall mismatch"
        );
        self.saved = true;
        Ok(
            json!({"format":"rigzen.tone.saved","mode":"catalog_draft","definition_id":id,"revision":self.revision,
            "draft_roundtrip_matches":true,"saved_on_device":false,"device_access":false,"device_write_allowed":false}),
        )
    }

    pub fn snapshot(&self) -> Result<Value> {
        let mut snapshot = json!({"mode":"catalog_draft","revision":self.revision,"saved":self.saved,
            "definition":self.current.as_ref().map(|d|&d.doc),
            "definition_id":self.current.as_ref().map(Draft::id).transpose()?,
            "device_access":false,"device_write_allowed":false});
        if let Some(hash) = self
            .current
            .as_ref()
            .and_then(|draft| draft.library.as_ref())
        {
            snapshot["library_sha256"] = json!(hash);
        }
        Ok(snapshot)
    }

    pub fn restore(doc: &Value, catalog: &Catalog) -> Result<Self> {
        let result = Self {
            current: Some(Draft::parse_stored(
                &serde_json::to_vec(&doc["definition"])?,
                catalog,
            )?),
            revision: serde_json::from_value(doc["revision"].clone())?,
            saved: serde_json::from_value(doc["saved"].clone())?,
        };
        ensure!(
            result.revision > 0 && result.snapshot()? == *doc,
            "invalid catalog draft checkpoint"
        );
        Ok(result)
    }
}
