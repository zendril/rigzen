//! Bind one QC installation and its H90 dependencies to archived targets.
//! Only inventories may come from the archives. All settings must be built
//! from the source. Paired simulations never issue a device permit.
use super::super::Pairings;
use super::{Installer, Playlist, Policy};
use crate::{
    capture::Qc,
    digest,
    h90::install::{Pair, PairInput},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

impl Installer {
    pub(super) fn paired_roles(&self) -> Result<(&String, Pairings, Vec<u8>)> {
        ensure!(self.presets.len() == 1, "select a single paired preset");
        let key = self.presets.keys().next().context("missing QC preset")?;
        let roles: Pairings = serde_json::from_value(self.pairings[key].clone())
            .context("paired plan requires a preset-load role")?;
        let mut order = vec![roles.on_preset_load.slot];
        if let Some(role) = roles.manual {
            order.push(role.slot);
        }
        ensure!(
            order.len() == self.programs.len()
                && order.iter().all(|k| self.programs.contains_key(k)),
            "the selection must contain only the programs used by this preset"
        );
        Ok((key, roles, order))
    }

    pub fn h90_pair_order(&self) -> Result<[u8; 2]> {
        let (_, _, slots) = self.paired_roles()?;
        slots
            .try_into()
            .map_err(|_| anyhow::anyhow!("expected a preset-load and a manual H90 role"))
    }

    /// Bind the complete paired selection as well as each independently
    /// reviewed standalone source. A change to either invalidates the pair.
    pub fn h90_pair(&self, playlist: &Playlist, policy: &Policy, input: PairInput) -> Result<Pair> {
        let order = self.h90_pair_order()?;
        let mut hashes = std::collections::BTreeMap::new();
        for slot in order {
            let source = super::super::Source::draft(
                None,
                Some(&self.programs[&slot].encode()?),
                None,
                None,
                None,
            )?;
            hashes.insert(slot, digest(&serde_json::to_vec(&source)?));
        }
        self.h90_plan(playlist, policy)?.pair(order, hashes, input)
    }

    /// An exact plan identifier runs the local rehearsal. A plan prepared
    /// against these observations cannot authorize an import or a save.
    pub fn paired_plan(
        &self,
        before: Qc,
        check: Qc,
        position: u8,
        playlist: &Playlist,
        policy: &Policy,
        simulate: Option<&str>,
    ) -> Result<Value> {
        let (key, roles, order) = self.paired_roles()?;
        let qc = self.qc_plan(before, check, position, None)?;
        let h90 = self.h90_plan(playlist, policy)?;
        let mut blockers = vec![];
        if qc.report()["can_stage"] != true {
            blockers.push("qc_destination_blocked");
        }
        if h90.report()["firmware_detected"] != true {
            blockers.push("missing_h90_target_identity");
        }
        if h90.report()["can_stage"] != true {
            blockers.push("h90_destination_blocked");
        }
        if !h90.all_new(&order) {
            blockers.push("requires_new_h90_programs_in_every_role");
        }
        let mut review = json!({
            "format":"rigzen.paired-install-plan","version":1,"offline_only":true,
            "device_write_allowed":false,"hardware_ready":false,"freshness_proven":false,
            "source_sha256":self.fingerprint,"pairings":roles,"import_order":order,
            "qc":qc.report(),"h90":h90.report(),"can_simulate":blockers.is_empty(),"blockers":blockers,
            "live_sequence_authorized":false,"each_physical_action_needs_a_fresh_individual_review":true
        });
        let id = digest(&serde_json::to_vec(&review)?);
        review["plan_id"] = id.clone().into();
        if let Some(expected) = simulate {
            ensure!(expected == id, "stale paired installation plan");
            ensure!(
                blockers.is_empty(),
                "paired installation blocked: {}",
                review["blockers"]
            );
            let programs = h90.simulate_creates(&order)?;
            let (recalled, preset) = qc.simulate()?;
            let links = self.exercise_pairing(key, &recalled, &programs.programs)?;
            ensure!(
                links["status"] == "simulated",
                "unresolved paired rehearsal"
            );
            review["simulation"] = json!({
                "qc":preset,"h90":programs.report,"pairings":links,"complete":true,
                "settings_source":"standalone_definitions","qc_baseline":"protected_directory_digests",
                "physical_reads":0,"physical_writes":0,"hardware_acceptance_passed":false
            });
        }
        Ok(review)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        firmware, h90, qc,
        source::{Load, Manual, Source},
    };
    use prost::Message;

    fn listing() -> Vec<u8> {
        #[derive(Message)]
        struct Folder {
            #[prost(string, tag = "1")]
            key: String,
            #[prost(bytes = "vec", repeated, tag = "7")]
            slots: Vec<Vec<u8>>,
        }
        let mut slots = vec![vec![]; 256];
        slots[0] = b"\x0a\x03one\x1a\x05Prior".to_vec();
        Folder {
            key: "list".into(),
            slots,
        }
        .encode_to_vec()
    }

    fn capture(t: u64) -> Result<Qc> {
        capture_with(t, b"models")
    }

    fn capture_with(t: u64, catalog: &[u8]) -> Result<Qc> {
        let directory = listing();
        let (listing, binding) =
            qc::wire::Directory::read_listing(&directory, 0, "Prior", digest(b"device"), t)?;
        let grid = qc::source::tests::install_grid("Prior");
        let mut snapshot = qc::parse_binary(&grid)?;
        snapshot.firmware = Some(firmware::COROS.into());
        snapshot.active_scene = Some('A');
        let report = serde_json::to_vec(&json!({"source":"live_working_grid","qc":snapshot,
            "session":{"device":"Quad Cortex","firmware":firmware::COROS,"position":0,"active_scene":0,
                 "dirty":false,"directory":listing,"binding":binding}}))?;
        Qc::decode(digest(&report), &report, &grid)?.with_target(&directory, catalog)
    }

    #[test]
    fn offline_plans_bind_raw_catalogs_but_accept_complete_token_rotation() -> Result<()> {
        use crate::qc::source::repository::tests::example;
        let source = Source::draft(
            Some(&qc::source::tests::install_grid("New")),
            None,
            None,
            None,
            None,
        )?;
        let installer = Installer::source(&source, &Default::default(), None)?;
        let plan = |a, b| installer.qc_plan(capture_with(1, a)?, capture_with(2, b)?, 7, None);
        let a = example("abc", false);
        let b = example("def", false);
        let c = example("uvw", false);
        let missing = example("uvw", true);
        let prior = plan(&a, &a)?;
        let fresh = plan(&a, &b)?;
        assert_eq!(fresh.report()["can_stage"], true);
        assert_eq!(
            fresh.report()["preflight"]["target_evidence"]["model_repository_bytes_match"],
            false
        );
        assert_eq!(
            fresh.report()["preflight"]["target_evidence"]["source_models"]["listed_layouts_match"],
            true
        );
        assert_ne!(prior.report()["plan_id"], fresh.report()["plan_id"]);
        assert!(
            fresh
                .stage(prior.report()["plan_id"].as_str().unwrap())
                .is_err()
        );
        let bad = plan(&missing, &missing)?;
        assert_eq!(
            bad.report()["preflight"]["blockers"],
            json!(["model_layout_mismatch"])
        );
        assert_eq!(plan(&a, &missing)?.report()["can_stage"], false);
        let vacant = |catalog: &[u8]| {
            qc::wire::VacantGrid::example(
                3,
                7,
                false,
                listing(),
                catalog,
                qc::source::tests::neutral_grid()?,
            )
        };
        assert!(plan(&a, &b)?.with_vacant(&vacant(&missing)?).is_err());
        let result = plan(&a, &b)?.with_vacant(&vacant(&c)?)?;
        let checked = &result.report()["vacant_position"];
        assert_eq!(checked["structural_checks_passed"], true);
        assert_eq!(
            checked["repository"]["comparison"],
            "all_model_blobs_changed"
        );
        assert_eq!(checked["directory_and_catalog_unchanged"], false);
        assert_eq!(result.report()["device_write_allowed"], false);
        Ok(())
    }

    #[test]
    fn vacant_observations_pin_the_previous_directory_and_never_enable_a_write() -> Result<()> {
        let source = Source::draft(
            Some(&qc::source::tests::install_grid("New")),
            None,
            None,
            None,
            None,
        )?;
        let installer = Installer::source(&source, &Default::default(), None)?;
        let plan = || installer.qc_plan(capture(1)?, capture(2)?, 7, None);
        let vacant =
            |time, position, dirty, catalog: &[u8], grid| -> Result<qc::wire::VacantGrid> {
                qc::wire::VacantGrid::example(time, position, dirty, listing(), catalog, grid)
            };
        let neutral = qc::source::tests::neutral_grid()?;
        let observe = |time, pos, dirty| vacant(time, pos, dirty, b"models", neutral.clone());
        let old = plan()?.report()["plan_id"].as_str().unwrap().to_string();
        let passed = plan()?.with_vacant(&observe(3, 7, false)?)?;
        assert_eq!(
            passed.report()["vacant_position"]["structural_checks_passed"],
            true
        );
        assert_eq!(passed.report()["device_write_allowed"], false);
        assert_eq!(passed.report()["hardware_ready"], false);
        let id = passed.report()["plan_id"].as_str().unwrap();
        let final_grid = |time, dirty, name| {
            vacant(
                time,
                7,
                dirty,
                b"models",
                qc::source::tests::install_grid(name),
            )
        };
        let inspection = passed.inspect_working(id, &final_grid(4, true, "Neutral")?)?;
        assert_eq!(inspection["unsaved_inspection_passed"], true);
        assert_eq!(inspection["name_pending_create"], true);
        assert_eq!(inspection["simulated_corrections"], 0);
        assert_eq!(inspection["save_verified"], false);
        assert_eq!(inspection["device_write_allowed"], false);
        assert!(
            passed
                .inspect_working(&old, &final_grid(4, true, "New")?)
                .is_err()
        );
        assert!(
            passed
                .inspect_working(id, &final_grid(3, true, "New")?)
                .is_err()
        );
        for buffer in [
            final_grid(4, false, "New")?,
            final_grid(4, true, "Other")?,
            observe(4, 7, true)?,
        ] {
            assert_eq!(
                passed.inspect_working(id, &buffer)?["unsaved_inspection_passed"],
                false
            );
        }
        let mut altered = qc::source::Definition::read(&qc::source::tests::install_grid("New"))?;
        altered.midi.on_load.clear();
        let changed = vacant(4, 7, true, b"models", altered.encode()?)?;
        let inspection = passed.inspect_working(id, &changed)?;
        assert_eq!(inspection["unsaved_inspection_passed"], false);
        assert_eq!(
            inspection["working_settings"]["difference_count_excluding_version_tags"],
            1
        );
        assert!(passed.stage(&old).is_err());
        let dirty = plan()?.with_vacant(&observe(3, 7, true)?)?;
        assert_eq!(dirty.report()["can_stage"], false);
        assert!(plan()?.with_vacant(&observe(2, 7, false)?).is_err());
        assert!(plan()?.with_vacant(&observe(3, 8, false)?).is_err());
        assert!(
            plan()?
                .with_vacant(&vacant(3, 7, false, b"new", neutral)?)
                .is_err()
        );
        let full = vacant(
            3,
            7,
            false,
            b"models",
            qc::source::tests::install_grid("Populated"),
        )?;
        assert_eq!(plan()?.with_vacant(&full)?.report()["can_stage"], false);
        Ok(())
    }

    #[test]
    fn paired_target_guards_the_complete_sequence_and_resolves_zero_pc() -> Result<()> {
        let source = Source::draft(
            Some(&qc::source::tests::install_grid("New")),
            Some(&h90::source::tests::program(false, None)),
            Some(&h90::source::tests::program(true, Some(42))),
            Some(Load {
                channel: 6,
                slot: 1,
                first_pc: 0,
            }),
            Some(Manual {
                slot: 12,
                scene: 'F',
            }),
        )?;
        let installer = Installer::source(&source, &Default::default(), None)?;
        let playlist = h90::install::guarded_target()?;
        let pin = playlist.inventory()?["init_candidates_by_sha256"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        let policy = Policy {
            allowed: [1, 12].into(),
            init_sha256: Some(pin),
        };
        let run = |pos, check, policy: &Policy, simulate: Option<&str>| {
            installer.paired_plan(
                capture(1)?,
                capture(check)?,
                pos,
                &playlist,
                policy,
                simulate,
            )
        };
        let preview = run(255, 2, &policy, None)?;
        assert_eq!(preview["can_simulate"], true, "{}", preview["blockers"]);
        assert!(preview.get("simulation").is_none());
        let id = preview["plan_id"].as_str();
        let result = run(255, 2, &policy, id)?;
        let done = &result["simulation"];
        assert_eq!(done["qc"]["storage"]["protected_directory_digests"], 255);
        assert_eq!(done["h90"]["import_order"], json!([1, 12]));
        assert_eq!(done["h90"]["unrelated_slots_unchanged"], 97);
        assert_eq!(done["pairings"]["on_preset_load"]["program_change"], 0);
        assert_eq!(done["pairings"]["manual"]["slot"], 12);
        assert_eq!(done["hardware_acceptance_passed"], false);
        assert_eq!(run(0, 2, &policy, None)?["can_simulate"], false);
        assert!(run(254, 2, &policy, id).is_err());
        assert!(run(255, 3, &policy, id).is_err());
        let partial = Policy {
            allowed: [12].into(),
            ..policy
        };
        let blocked = run(255, 2, &partial, None)?;
        assert_eq!(blocked["can_simulate"], false);
        assert!(run(255, 2, &partial, blocked["plan_id"].as_str()).is_err());
        Ok(())
    }
}
