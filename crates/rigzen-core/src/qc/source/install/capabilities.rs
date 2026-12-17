//! Report what this definition actually needs. Reuse the compiler and the
//! production encoders. No settings, recordings or plans can grant access.
use super::*;
use crate::qc::{edit, models};

pub(super) fn owner(at: Address) -> String {
    match at {
        Address::Cell { row, column } => format!("R{}C{}", row + 1, column + 1),
        Address::Tempo => "tempo".into(),
        Address::Input { row } => format!("R{}.input", row + 1),
        Address::Output { row } => format!("R{}.output", row + 1),
        Address::Mixer { row } => format!("R{}.mixer", row + 1),
        Address::Splitter { row } => format!("R{}.splitter", row + 1),
        Address::Combined { row } => format!("R{}.combined_splitter", row + 1),
    }
}

#[derive(Default, Serialize)]
struct Counts {
    controls: usize,
    editable: usize,
    protected: usize,
    writable_on_build: usize,
    requires_matching_default: usize,
    exact_native_replay: usize,
    working_value_readbacks: usize,
}

pub(crate) fn capabilities(d: &Definition, paired: bool, compact: bool) -> Result<Value> {
    let review = super::readiness(d, None, paired, None)?;
    let mut editable = BTreeSet::new();
    d.clone().visit_states(|key, _, _, _, _| {
        editable.insert(key.to_owned());
        Ok(())
    })?;
    let mut assignments = BTreeSet::new();
    let mut protected = BTreeSet::new();
    let mut encoded = BTreeMap::new();
    let mut bypass = BTreeMap::new();
    for op in Compiler::compile(d)? {
        match &op {
            Operation::Parameter {
                at,
                index,
                expression,
                scene_assigned,
                ..
            } => {
                let key = (owner(*at), *index);
                if *expression != plain_expression() {
                    protected.insert(key.clone());
                }
                if *scene_assigned && sparse::one(1, &op).is_ok() {
                    assignments.insert(key);
                }
            }
            Operation::Value { at, index, .. } => {
                let ok = sparse::one(1, &op).is_ok();
                let bits = encoded.entry((owner(*at), *index)).or_insert((true, false));
                bits.0 &= ok;
                bits.1 |= sparse::exact_shared(&op);
            }
            Operation::AssignBypass {
                at,
                model,
                scene_assigned,
            } => {
                let read = models::model(*model).and_then(|m| m.readback.as_ref());
                let pos = owner(*at);
                let observed = read.is_some_and(|r| {
                    if *scene_assigned {
                        r.scene_bypass
                    } else {
                        r.shared_bypass
                    }
                });
                bypass.insert(
                    pos.clone(),
                    json!({"scene_assigned":scene_assigned,
                    "source_edit":editable.contains(&format!("{pos}.bypass")),
                    "build":!*scene_assigned || sparse::one(1,&op).is_ok(),
                    "windows_readback":observed}),
                );
            }
            _ => {}
        }
    }
    let mut positions = BTreeMap::new();
    let mut summary = Counts::default();
    d.visit_layout(|pos,m,role|{
        let descriptor=models::model(m.id);
        let observed=descriptor.and_then(|model|model.readback.as_ref());
        let mut fields=Vec::new();
        let mut counts=Counts::default();
        let mut restrictions=BTreeMap::<&str,BTreeMap<&str,Vec<usize>>>::new();
        for p in &m.parameters {
            let i=p.index;
            let key=(pos.clone(),i);
            let assigned=matches!(p.values,States::Scenes(_));
            let (request,native)=encoded.get(&key).copied().unwrap_or_default();
            let can_assign=assignments.contains(&key);
            let builds=request && (!assigned || can_assign);
            let catalog=models::control(m.id,i);
            let source_edit=(pos!="tempo" && catalog.and_then(|c|c.range()).is_some())
                || editable.contains(&format!("{pos}.param[{i}]"));
            let readback=observed.is_some_and(|r|if assigned {r.scene.contains(&i)}else{r.shared.contains(&i)});
            for c in [&mut counts,&mut summary] {
                c.controls+=1;
                c.editable+=usize::from(source_edit);
                c.protected+=usize::from(!source_edit);
                c.writable_on_build+=usize::from(builds);
                c.requires_matching_default+=usize::from(!builds);
                c.exact_native_replay+=usize::from(builds&&native);
                c.working_value_readbacks+=usize::from(readback);
            }
            let method=if !builds {"match_default"}else if native {"exact_shared_normalized"}else{"sparse"};
            let reason=match catalog.map(|c|&c.domain) {
                Some(models::Domain::Native{reason,..})=>Some(*reason),
                Some(models::Domain::Mic | models::Domain::Selector{..})=>Some("selector_requires_observed_default"),
                Some(models::Domain::Switch{..}) if !source_edit && p.expression.is_some()=>Some("switch_expression_present"),
                Some(models::Domain::Switch{..}) if !source_edit=>Some("switch_edit_restricted"),
                None=>Some("unregistered_or_native_trailer"),
                _ if !builds=>Some("no_verified_writer_for_scope"),
                _ if !source_edit=>Some("source_edit_restricted"),
                _=>None
            };
            if !source_edit && role.is_none() {
                restrictions.entry(reason.unwrap_or("source_edit_restricted")).or_default()
                    .entry(method).or_default().push(i);
            }
            if !compact {
                fields.push(json!({"index":i,"key":super::super::author::setting_key(m.id,i),
                    "unit":p.unit,"scope":if assigned{"scenes"}else{"shared"},
                    "source_edit":source_edit,"build":method,"reason":reason,
                    "live_parameter_editor":role.is_none() && edit::supported(m.id,i,assigned),
                    "expression_must_match":protected.contains(&key),
                    "scene_assignment_encoder":assigned.then_some(can_assign),
                    "windows_value_readback":readback,
                    "windows_assignment_readback":assigned.then(||observed.is_some_and(|r|r.assign.contains(&i)))}));
            }
        }
        let mut position=json!({"model":m.id,"name":descriptor.map(|model|model.name).or(m.name.as_deref()),
            "grid_block":role.is_none(),"counts":counts,
            "known_layout":descriptor.is_some() || (role.is_some() && m.id==models::BOOK.tempo.id),
            "windows_insertion_readback":role.is_none().then(||observed.is_some_and(|r|r.insert))});
        if role.is_none(){position["protected_by_reason"]=json!(restrictions);}
        if let Some(v)=bypass.remove(&pos){position["bypass"]=v;}
        if !compact {
            position["controls"]=Value::Array(fields);
            if role.is_some(){
                let lanes=super::super::variation::lane_controls(&pos,m);
                if !lanes.is_empty(){position["lane_variations"]=json!(lanes);}
            }
        }
        positions.insert(pos,position);
    });
    let stomp_blockers = stomp::blockers(d);
    let stomps=d.stomps.assignments.iter().map(|a|{
        let id=d.rows.get(a.row as usize).and_then(|r|r.cells.get(a.column as usize))
            .and_then(Option::as_ref).map(|b|b.model.id);
        let read=id.and_then(models::model).and_then(|m|m.readback.as_ref());
        let moves=(0..8).filter(|&to|u8::try_from(a.stomp_index).is_ok_and(|from|d.stomp_group(from,to).is_ok())).collect::<Vec<_>>();
        json!({"switch":a.stomp_index,"address":format!("R{}C{}",u64::from(a.row)+1,u64::from(a.column)+1),
            "primary":stomp::primary(a),"momentary":d.stomps.momentary.get(&a.stomp_index),
            "move_group_to":moves,"build":stomp_blockers.is_empty(),
            "windows_primary_latch_readback":stomp_blockers.is_empty() && read.is_some_and(|r|r.primary_latch)})
    }).collect::<Vec<_>>();
    let mut path = review["routing"].clone();
    if !compact {
        path["row_inventory"] = paths::row_inventory(d);
    }
    if compact {
        path.as_object_mut()
            .context("missing routing")?
            .remove("scenes");
    }
    let active = d.midi.on_load.len() + d.midi.general.len() + d.midi.general_v2.len();
    let midi = if d.midi.is_empty() {
        "none"
    } else if paired && readiness::sole_pc(d).is_some() && d.default_scene == 'A' {
        "single_on_load_pc"
    } else {
        "unsupported"
    };
    let workflow = if d.midi.is_empty() && !paired {
        "qc_only"
    } else if !paired {
        "unresolved_midi"
    } else {
        "paired"
    };
    let mut paired_limits = review["blockers"].clone();
    if workflow == "qc_only" {
        paired_limits
            .as_array_mut()
            .context("invalid QC readiness")?
            .extend(
                readiness::pairing_issues(d, false)
                    .into_iter()
                    .map(Value::String),
            );
    }
    Ok(
        json!({"name":d.name,"models":positions,"counts":summary,"default_scene":d.default_scene,
        "route":path,"stomps":stomps,"stomp_blockers":stomp_blockers,"midi":{"active_messages":active,"build":midi,"paired":paired},
        "working_build_blockers":compute::target_issues(d,&review["routing"]),
        "stored_port_trial":if paired {None}else{super::working::stored_port_profile(d)},
        "install_workflow":workflow,"install_blockers":review["blockers"],
        "paired_install_blockers":paired_limits,
        "requires_matching_defaults":review["must_match_observed_defaults"]["global_fields"],
        "factory_defaults_verified":false}),
    )
}
