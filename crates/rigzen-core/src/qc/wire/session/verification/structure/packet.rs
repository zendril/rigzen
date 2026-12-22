//! Minimal protobuf messages. A Grid patch contains one address, never
//! settings or routing. GridMove contains exactly one drop and the model
//! IDs as observed *before* the change. See docs/qc-chain.md.
use super::*;

#[derive(Message)]
struct Patch {
    #[prost(uint32, tag = "1")]
    action: u32,
    #[prost(uint64, tag = "2")]
    request: u64,
    #[prost(message, required, tag = "3")]
    preset: PatchPreset,
}
#[derive(Message)]
struct PatchPreset {
    #[prost(message, required, tag = "11")]
    chain: PatchChain,
}
#[derive(Message)]
struct PatchChain {
    #[prost(message, required, tag = "5")]
    model: PatchModel,
    #[prost(uint32, required, tag = "14")]
    row: u32,
}
#[derive(Message)]
struct PatchModel {
    #[prost(uint32, optional, tag = "1")]
    model: Option<u32>,
    #[prost(uint32, required, tag = "5")]
    column: u32,
}

#[derive(Message)]
struct Relocation {
    #[prost(message, required, tag = "2")]
    drop: DropCell,
    #[prost(message, required, tag = "3")]
    before: Layout,
}
#[derive(Message)]
struct DropCell {
    #[prost(uint32, tag = "1")]
    source_row: u32,
    #[prost(uint32, tag = "2")]
    source_column: u32,
    #[prost(uint32, tag = "3")]
    target_row: u32,
    #[prost(uint32, tag = "4")]
    target_column: u32,
    #[prost(bool, tag = "5")]
    commit: bool,
}
#[derive(Message)]
struct Layout {
    #[prost(message, repeated, tag = "1")]
    rows: Vec<Models>,
}
#[derive(Message)]
struct Models {
    #[prost(uint32, repeated, packed = "true", tag = "1")]
    ids: Vec<u32>,
}

pub(super) fn encode(request: u64, row: u8, change: Change, preset: &Preset) -> (u16, Vec<u8>) {
    let target_row = u32::from(change.target_row(row));
    let row = u32::from(row);
    let (action, column, model) = match change {
        Change::Move { from, to, .. } | Change::Transfer { from, to, .. } => {
            let rows = preset
                .chains
                .iter()
                .map(|lane| Models {
                    ids: lane.models.iter().map(|m| m.hash).collect(),
                })
                .collect();
            // The published drop has no action or request ID. Only a
            // separate, correlated working read can confirm its effect.
            let body = Relocation {
                drop: DropCell {
                    source_row: row,
                    target_row,
                    source_column: from.into(),
                    target_column: to.into(),
                    commit: true,
                },
                before: Layout { rows },
            };
            return (GRID_MOVE, body.encode_to_vec());
        }
        Change::Remove { column, .. } => (2, column, None),
        Change::Replace { column, after, .. } => (1, column, Some(after)),
    };
    let model = PatchModel {
        model,
        column: column.into(),
    };
    let preset = PatchPreset {
        chain: PatchChain { row, model },
    };
    (
        wire::GRID,
        Patch {
            action,
            request,
            preset,
        }
        .encode_to_vec(),
    )
}
