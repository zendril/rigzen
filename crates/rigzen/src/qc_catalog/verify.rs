use super::*;
use rigzen_core::qc::{sweep::Isolation, wire::VerificationPlan};

#[cfg(test)]
mod tests;

#[derive(clap::Args)]
pub struct Options {
    /// Exact private backup of a selected vacant QC position, from read qc --target --vacant-position.
    #[arg(long)]
    capture: PathBuf,
    /// Second zero-based blank slot in the same local setlist.
    #[arg(long)]
    spare: u8,
    /// One or more catalog IDs, comma-separated. Omit for eligible model classes.
    #[arg(long, value_delimiter = ',')]
    id: Vec<u32>,
    /// Test a complete serial tone on the disconnected row of a clean blank.
    #[arg(long, conflicts_with_all = ["id", "per_model", "discard_existing"])]
    tone: Option<PathBuf>,
    /// Private local capture and IR metadata. Rechecked against the QC before any insertion.
    #[arg(long, requires = "tone")]
    library: Option<PathBuf>,
    /// Original hardware catalog when the draft was pinned by a separate QC handshake.
    #[arg(long, requires = "tone")]
    catalog: Option<PathBuf>,
    /// Require a fresh exact match to the measured insertion values for this QC.
    #[arg(long)]
    evidence: Vec<PathBuf>,
    /// Only numeric controls without verified adjustment and reversal in the provided evidence.
    #[arg(long, requires="id", conflicts_with_all=["tone","per_model","discard_existing","clear_only","extended","structure","mic_map","scene_key"])]
    unverified: bool,
    /// Reverse shared mic levels, mic switches and visible room controls on 1–16 exact models. No IR selection.
    #[arg(long, requires="id", conflicts_with_all=["mic_bypass","two_switch_shared","two_switch_scene","bypass_only","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence","library","catalog","revision","restore_retained"])]
    cabinet: bool,
    /// Reverse five hidden room settings on eligible plugin cabinets or Lite IR loaders, one setting at a time.
    #[arg(long, requires="id", conflicts_with_all=["mic_exchange","cabinet","mic_bypass","inserted_bypass","two_switch_shared","two_switch_scene","bypass_only","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence","library","catalog","revision","restore_retained"])]
    hidden_room: bool,
    /// Reverse each cabinet's two declared factory microphone defaults, one channel at a time.
    #[arg(long, requires="id", conflicts_with_all=["cabinet","mic_bypass","inserted_bypass","two_switch_shared","two_switch_scene","bypass_only","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence","library","catalog","revision","restore_retained"])]
    mic_exchange: bool,
    /// Use only a reviewed two-channel insertion mismatch confirmed by completed v9 and v11 journals.
    #[arg(long, requires_all=["id","evidence"], conflicts_with_all=["mic_exchange","hidden_room","hidden_effects","cabinet","mic_bypass","inserted_bypass","two_switch_shared","two_switch_scene","bypass_only","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","library","catalog","revision","restore_retained"])]
    measured_mic_exchange: bool,
    /// Test both mic bypass switches on one reviewed cabinet, restoring each separately.
    #[arg(long, requires="id", conflicts_with_all=["bypass_only","per_model","tone","unverified","extended","discard_existing","clear_only","structure","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence"])]
    mic_bypass: bool,
    /// Reverse reviewed hidden delay and reverb controls in a clean, isolated batch of 1 through 16 IDs.
    #[arg(long, requires="id", conflicts_with_all=["mic_exchange","hidden_room","cabinet","mic_bypass","inserted_bypass","two_switch_shared","two_switch_scene","bypass_only","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence","library","catalog","revision","restore_retained"])]
    hidden_effects: bool,
    /// Enable and restore a bypassed plugin on a disconnected row. Require all eight initial bypass flags.
    #[arg(long, requires="id", conflicts_with_all=["cabinet","bypass_only","mic_bypass","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence","library","catalog","revision","restore_retained"])]
    inserted_bypass: bool,
    /// Reverse one shared setting with two measured prerequisites from the same complete v6 trial.
    #[arg(long, requires_all=["id","evidence"], conflicts_with_all=["bypass_only","mic_bypass","inserted_bypass","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","library","catalog","revision","restore_retained","two_switch_scene"])]
    two_switch_shared: Option<String>,
    /// Assign one setting after both its v6 prerequisite trials and its v15 shared reversal.
    #[arg(long, requires_all=["id","evidence"], conflicts_with_all=["bypass_only","mic_bypass","inserted_bypass","per_model","tone","unverified","extended","discard_existing","clear_only","structure","parallel","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","library","catalog","revision","restore_retained","two_switch_shared"])]
    two_switch_scene: Option<String>,
    /// Test and reverse only shared bypass on ordinary numeric models.
    #[arg(long, requires="id", conflicts_with_all=["per_model","tone","unverified","extended","discard_existing","clear_only","structure","mic_map","scene_key","scene_batch","coupled_selector","looper_menu","evidence"])]
    bypass_only: bool,
    /// Full revised tone with the same blocks and numeric keys. Repeat in order.
    #[arg(long, requires = "tone")]
    revision: Vec<PathBuf>,
    /// Separately test switches, named choices and dependent controls on an isolated row.
    #[arg(long, conflicts_with_all = ["tone","discard_existing","clear_only"])]
    extended: bool,
    /// Test a single observed Multivoicer selector and its four side effects on an isolated blank.
    #[arg(long, requires="id", value_parser=["VOICING","MIDI CH"],
        conflicts_with_all=["structure","extended","tone","per_model","discard_existing","clear_only","mic_map","scene_key","scene_batch","unverified","evidence","looper_menu"])]
    coupled_selector: Option<String>,
    /// Separately restore four retained VOICING intervals. Requires its earlier isolated trial folder.
    #[arg(long, requires = "coupled_selector", value_name = "PRIOR_TRIAL")]
    restore_retained: Option<PathBuf>,
    /// Test and reverse each choice of one exact Looper X configuration menu on a clean isolated blank.
    #[arg(long,requires="id",conflicts_with_all=["structure","extended","tone","per_model","discard_existing","clear_only","mic_map","scene_key","unverified","evidence"])]
    looper_menu: Option<String>,
    /// Verify structural edits on a disconnected test row. Transfer, collapse and the stereo probe require --parallel.
    #[arg(long, value_parser = ["remove","replace","move","transfer","collapse","stereo"], conflicts_with_all = ["tone","id","per_model","extended","discard_existing","clear_only","evidence"])]
    structure: Option<String>,
    /// Verify the chosen edit on both branches of a disconnected split.
    // Clap waives a requirement if a different option conflicts with it.
    // Reject all other trial modes on this flag itself as well.
    #[arg(long, requires = "structure", conflicts_with_all = [
        "tone","id","per_model","extended","discard_existing","clear_only","evidence",
        "mic_map","scene_key","scene_batch","coupled_selector","looper_menu",
        "bypass_only","mic_bypass","unverified","restore_retained","revision","library","catalog"
    ])]
    parallel: bool,
    /// Verify both factory mic menus on a single reviewed cabinet specified with --id.
    #[arg(long, requires="id", conflicts_with_all=["structure","extended","tone","per_model","discard_existing","clear_only"])]
    mic_map: Option<PathBuf>,
    /// Test assigning one ordinary catalog control to scenes, editing A and reversing it on an isolated row.
    #[arg(long,requires="id",conflicts_with_all=["structure","extended","tone","per_model","discard_existing","clear_only","mic_map"])]
    scene_key: Option<String>,
    /// Isolate controls or bypass on A. Hidden room and effects require matching v17 and v19 evidence respectively.
    #[arg(long, requires="id", value_parser=["numeric","switches","all","dependent","measured","bypass","shared-bypass","shared","activated","sync","sync-group","parent-switch","alternate-parent","fixed-parents","cabinet-phi","hidden-room","hidden-effects"],
        requires_if("dependent","evidence"), requires_if("measured","evidence"), requires_if("shared-bypass","evidence"), requires_if("shared","evidence"), requires_if("activated","evidence"), requires_if("sync","evidence"), requires_if("sync-group","evidence"), requires_if("parent-switch","evidence"), requires_if("alternate-parent","evidence"), requires_if("fixed-parents","evidence"), requires_if("cabinet-phi","evidence"), requires_if("hidden-room","evidence"), requires_if("hidden-effects","evidence"),
        conflicts_with_all=["library","catalog","revision","restore_retained","structure","extended","tone","per_model","discard_existing","clear_only","mic_map","scene_key","unverified","looper_menu"])]
    scene_batch: Option<String>,
    /// Maximum number of eligible controls to exercise per model. Zero includes all.
    #[arg(long, default_value_t = 0)]
    per_model: usize,
    /// Permanently lose only the exact unsaved starting buffer in the supplied archive.
    #[arg(long)]
    discard_existing: bool,
    /// Only clear the exact archived unsaved test grid and finish on --spare.
    #[arg(long,requires="discard_existing",conflicts_with_all=["id","tone","per_model"])]
    clear_only: bool,
    /// Confirm both XLR cables are disconnected.
    #[arg(long)]
    xlr_disconnected: bool,
    /// Confirm headphones cannot produce sound.
    #[arg(long)]
    headphones_off: bool,
    /// Run a single batch with monitored outputs muted. No audio or preset writes.
    #[arg(long,requires_all=["out","muted","approve"])]
    execute: bool,
    /// Confirm all monitoring is isolated, editors closed and the rig will stay untouched.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Exact plan ID from the offline preview.
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// New private run folder for the journal and readbacks.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

impl Options {
    pub(super) fn run(self) -> Result<serde_json::Value> {
        ensure!(
            !self.parallel || self.structure.is_some(),
            "--parallel requires a selected --structure operation"
        );
        ensure!(
            self.parallel
                || !matches!(
                    self.structure.as_deref(),
                    Some("transfer" | "collapse" | "stereo")
                ),
            "transfer, collapse and stereo require --parallel"
        );
        let backup = archive::checked(&self.capture)?;
        let isolation = Isolation {
            xlr_disconnected: self.xlr_disconnected,
            headphones_off: self.headphones_off,
            h90_slot: None,
        };
        ensure!(
            self.evidence.is_empty()
                || self.measured_mic_exchange
                || self.tone.is_some()
                || self.unverified
                || self.two_switch_shared.is_some()
                || self.two_switch_scene.is_some()
                || matches!(
                    self.scene_batch.as_deref(),
                    Some(
                        "dependent"
                            | "measured"
                            | "shared-bypass"
                            | "shared"
                            | "activated"
                            | "sync"
                            | "sync-group"
                            | "parent-switch"
                            | "alternate-parent"
                            | "fixed-parents"
                            | "cabinet-phi"
                            | "hidden-room"
                            | "hidden-effects"
                    )
                ),
            "use --evidence with --tone, --unverified, --measured-mic-exchange, a two-switch trial or a scene batch that requires shared evidence"
        );
        let plan = if let Some(key) = self
            .two_switch_shared
            .as_deref()
            .or(self.two_switch_scene.as_deref())
        {
            let [id] = self.id.as_slice() else {
                anyhow::bail!("choose one QC two-switch model")
            };
            let book = with_evidence(Catalog::from_target(backup.qc_catalog()?)?, self.evidence)?;
            VerificationPlan::two_switch(
                backup.vacant()?,
                self.spare,
                *id,
                key,
                self.two_switch_scene.is_some(),
                isolation,
                &book,
            )?
        } else if let Some(key) = self.coupled_selector {
            let [id] = self.id.as_slice() else {
                anyhow::bail!("choose only --id 18012 with --coupled-selector")
            };
            if let Some(prior) = self.restore_retained {
                let catalog = Catalog::from_target(backup.qc_catalog()?)?;
                let evidence = with_evidence(catalog, vec![prior])?;
                VerificationPlan::restore_retained(
                    backup.vacant()?,
                    self.spare,
                    *id,
                    &key,
                    isolation,
                    &evidence,
                )?
            } else {
                VerificationPlan::coupled_selector(
                    backup.vacant()?,
                    self.spare,
                    *id,
                    &key,
                    isolation,
                )?
            }
        } else if let Some(key) = self.looper_menu {
            let [id] = self.id.as_slice() else {
                anyhow::bail!("choose only --id 27000 with --looper-menu")
            };
            VerificationPlan::looper_menu(backup.vacant()?, self.spare, *id, &key, isolation)?
        } else if self.hidden_room {
            VerificationPlan::hidden_room(backup.vacant()?, self.spare, &self.id, isolation)?
        } else if self.measured_mic_exchange {
            let [id] = self.id.as_slice() else {
                anyhow::bail!("choose one cabinet for --measured-mic-exchange")
            };
            let book = with_evidence(Catalog::from_target(backup.qc_catalog()?)?, self.evidence)?;
            VerificationPlan::measured_mic_exchange(
                backup.vacant()?,
                self.spare,
                *id,
                isolation,
                &book,
            )?
        } else if self.mic_exchange {
            VerificationPlan::mic_exchange(backup.vacant()?, self.spare, &self.id, isolation)?
        } else if self.cabinet {
            VerificationPlan::cabinet(backup.vacant()?, self.spare, &self.id, isolation)?
        } else if self.mic_bypass {
            let [id] = self.id.as_slice() else {
                anyhow::bail!("choose a single QC cabinet for --mic-bypass");
            };
            VerificationPlan::mic_bypass(backup.vacant()?, self.spare, *id, isolation)?
        } else if self.hidden_effects {
            VerificationPlan::hidden_effects(backup.vacant()?, self.spare, &self.id, isolation)?
        } else if self.inserted_bypass {
            VerificationPlan::inserted_bypass(backup.vacant()?, self.spare, &self.id, isolation)?
        } else if self.bypass_only {
            VerificationPlan::bypass_only(backup.vacant()?, self.spare, &self.id, isolation)?
        } else if self.unverified {
            let measurements =
                with_evidence(Catalog::from_target(backup.qc_catalog()?)?, self.evidence)?;
            VerificationPlan::unverified(
                backup.vacant()?,
                self.spare,
                &self.id,
                isolation,
                &measurements,
            )?
        } else if self.clear_only {
            VerificationPlan::clear_test(backup.vacant()?, self.spare, isolation)?
        } else if let Some(tone) = self.tone {
            ensure!(self.revision.len() < 32, "too many tone revisions");
            let docs = std::iter::once(&tone)
                .chain(&self.revision)
                .map(|path| read(path))
                .collect::<Result<Vec<_>>>()?;
            let base = match self.catalog {
                Some(path) => load(&path)?,
                None => Catalog::from_target(backup.qc_catalog()?)?,
            };
            let book = with_evidence(base, self.evidence)?;
            let book = if let Some(path) = self.library {
                book.with_library(&read(&path)?)?
            } else {
                book
            };
            VerificationPlan::for_tone(backup.vacant()?, self.spare, &docs, isolation, Some(&book))?
        } else if let Some(operation) = self.structure {
            let kind = serde_json::from_value(operation.into())?;
            if self.parallel {
                VerificationPlan::parallel_structure(backup.vacant()?, self.spare, kind, isolation)?
            } else {
                VerificationPlan::structure(backup.vacant()?, self.spare, kind, isolation)?
            }
        } else if let Some(kind) = self.scene_batch {
            if matches!(
                kind.as_str(),
                "dependent"
                    | "measured"
                    | "shared-bypass"
                    | "shared"
                    | "activated"
                    | "sync"
                    | "sync-group"
                    | "parent-switch"
                    | "alternate-parent"
                    | "fixed-parents"
                    | "cabinet-phi"
                    | "hidden-room"
                    | "hidden-effects"
            ) {
                let book =
                    with_evidence(Catalog::from_target(backup.qc_catalog()?)?, self.evidence)?;
                if matches!(
                    kind.as_str(),
                    "shared-bypass"
                        | "shared"
                        | "activated"
                        | "sync"
                        | "sync-group"
                        | "parent-switch"
                        | "alternate-parent"
                        | "fixed-parents"
                        | "cabinet-phi"
                        | "hidden-room"
                        | "hidden-effects"
                ) {
                    VerificationPlan::shared_scene_batch(
                        backup.vacant()?,
                        self.spare,
                        &self.id,
                        &kind,
                        isolation,
                        &book,
                    )?
                } else if kind == "measured" {
                    VerificationPlan::measured_scene_batch(
                        backup.vacant()?,
                        self.spare,
                        &self.id,
                        isolation,
                        &book,
                    )?
                } else {
                    VerificationPlan::dependent_scene_batch(
                        backup.vacant()?,
                        self.spare,
                        &self.id,
                        isolation,
                        &book,
                    )?
                }
            } else {
                VerificationPlan::scene_batch(
                    backup.vacant()?,
                    self.spare,
                    &self.id,
                    &kind,
                    isolation,
                )?
            }
        } else if let Some(key) = self.scene_key {
            let [id] = self.id.as_slice() else {
                anyhow::bail!("select exactly one QC model for --scene-key")
            };
            VerificationPlan::scene_control(backup.vacant()?, self.spare, *id, &key, isolation)?
        } else if let Some(path) = self.mic_map {
            let [model] = self.id.as_slice() else {
                anyhow::bail!("select exactly one QC cabinet with --id for a microphone trial");
            };
            VerificationPlan::microphones(
                backup.vacant()?,
                self.spare,
                *model,
                &read(&path)?,
                isolation,
            )?
        } else if self.extended {
            VerificationPlan::extended(
                backup.vacant()?,
                self.spare,
                &self.id,
                self.per_model,
                isolation,
            )?
        } else {
            VerificationPlan::new(
                backup.vacant()?,
                self.spare,
                &self.id,
                self.per_model,
                self.discard_existing,
                isolation,
            )?
        };
        if !self.execute {
            return Ok(plan.review().clone());
        }
        #[cfg(not(windows))]
        anyhow::bail!("QC verification execution requires Windows");
        #[cfg(windows)]
        {
            use std::io::Write;
            let review = serde_json::to_vec_pretty(plan.review())?;
            let permit = plan.approve(self.approve.as_deref().context("missing plan ID")?)?;
            let dir = self.out.context("missing private run directory")?;
            std::fs::create_dir(&dir).context("use a new private QC verification folder")?;
            write_new(&dir.join("plan.json"), &review)?;
            backup.duplicate(&dir.join("before"))?;
            let mut log = std::fs::File::create_new(dir.join("events.jsonl"))?;
            let mut sequence = 0u32;
            let result = crate::live::quad::verify_models(permit, |mut entry, grid| {
                sequence += 1;
                entry["sequence"] = sequence.into();
                if let Some(data) = grid {
                    let file = format!("grid-{sequence:06}.pb");
                    write_new(&dir.join(&file), data)?;
                    entry["file"] = file.into();
                }
                writeln!(log, "{entry}")?;
                log.sync_all()?;
                Ok(())
            });
            let result = result.context("verification stopped. Inspect the private journal and current QC state before any further action. Never repeat a possible delivery")?;
            write_new(
                &dir.join("result.json"),
                &serde_json::to_vec_pretty(&result)?,
            )?;
            Ok(result)
        }
    }
}
