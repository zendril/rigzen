//! Read dependencies directly from checked source state. This projection
//! never changes the manifest or digest of an existing source.
use super::*;

pub(crate) fn asset_loader(id: u32) -> Result<(AssetKind, usize)> {
    let loader = super::super::profile::RULES.loader(id)?;
    Ok((loader.kind, loader.channels))
}

impl Definition {
    pub(crate) fn recovery_requirements(
        &self,
        models: &mut BTreeSet<u32>,
        cells: &mut BTreeSet<u32>,
    ) -> Value {
        let mut blocks = BTreeMap::new();
        let mut model = |at: String, m: &Model| {
            models.insert(m.id);
            let fields = m
                .parameters
                .iter()
                .map(|p| {
                    let mut field = json!({"index":p.index,"name":p.name,"unit":p.unit,
                    "per_scene":matches!(p.values,States::Scenes(_))});
                    if let Some(expression) = &p.expression {
                        field["expression"] = json!(expression);
                    }
                    if p.unit == "mic_selector" {
                        field["microphones"] = json!(p.values);
                    }
                    field
                })
                .collect::<Vec<_>>();
            blocks.insert(at,json!({"id":m.id,"name":m.name,"controls":fields,
                "bypass_expression":m.bypass_expression,"expression_bypass_info":m.expression_bypass_info,
                "sidechain_source":m.sidechain_source,"sidechain_sink":m.sidechain_sink}));
        };
        model("tempo".into(), &self.tempo_program);
        let mut routing = vec![];
        for (i, row) in self.rows.iter().enumerate() {
            let row_id = format!("R{}", i + 1);
            routing.push(json!({"row":row_id,"input_port":row.input_port,"output_port":row.output_port,
                "splits":row.split_points,"split_bypass":row.split_bypass,"mix_bypass":row.mix_bypass}));
            for (role, lane) in [
                ("input", Some(&row.input)),
                ("output", Some(&row.output)),
                ("splitter", row.splitter.as_ref()),
                ("combined_splitter", row.combined_splitter.as_ref()),
                ("mixer", row.mixer.as_ref()),
            ] {
                if let Some(lane) = lane {
                    model(format!("{row_id}.{role}"), lane);
                }
            }
            for (j, cell) in row.cells.iter().enumerate() {
                if let Some(cell) = cell {
                    cells.insert(cell.model.id);
                    model(format!("{row_id}C{}", j + 1), &cell.model);
                }
            }
        }
        json!({"provenance":self.firmware,"blocks":blocks,"routing":routing,
            "stomps":self.stomps.assignments,"momentary":self.stomps.momentary,"midi":self.midi,
            "default_scene":self.default_scene})
    }
}
