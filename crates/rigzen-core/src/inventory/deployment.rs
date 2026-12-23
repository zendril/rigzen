//! Project verified, ephemeral receiver checks. Never import claims from a JSON report.
use super::*;
use crate::sound::{
    Status,
    deployment::{Device, restore::Job},
    recovery::Review,
};
use stages::Recovery;

impl Builder {
    pub fn add_deployment(
        &mut self,
        bytes: &[u8],
        review: &Review<'_>,
        read: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<()> {
        ensure!(self.deployment.is_none(), "only one inventory layout");
        let (_, check) = Job::assess(bytes, review, read)?;
        let ready = check.ready();
        for sound in &check.sounds {
            let portable = match sound.standalone {
                Status::Portable if sound.standalone_rebuilt => Supported,
                Status::RequiresReference if sound.resolved => Partial,
                Status::Unsupported => Unsupported,
                _ => Blocked,
            };
            let recovery = Recovery {
                portable,
                reconstruct: if sound.reconstructed {
                    Supported
                } else {
                    Blocked
                },
                reopen: if sound.reopened {
                    Supported
                } else if sound.reconstructed {
                    Blocked
                } else {
                    Unverified
                },
                deploy: if ready { Supported } else { Blocked },
                replacement: Unverified,
            };
            let reason = sound.failure.unwrap_or(if !ready {
                "layout_held"
            } else if portable == Partial {
                "resolved_by_layout"
            } else {
                "simulated_rebuild"
            });
            let family = match sound.device {
                Device::Qc => "qc",
                Device::H90 => "h90",
            };
            self.rows.push(Row::new(format!("deployment/{family}/{}",sound.key),"managed_sound",
                family,&sound.key,Stages{author:if sound.resolved{Supported}else{Partial},scene:NotApplicable,recovery:Some(recovery),..Stages::default()},reason,
                json!({"standalone":sound.standalone,"resolved_in_layout":sound.resolved,"relationships":sound.links,
                    "simulated_only":true,"physical_restore_verified":false})));
        }
        self.deployment = Some(
            json!({"review_sha256":check.review_sha256,"selected":check.sounds.len(),
            "simulated_placement_clear":check.placement_ok,"compatible_profiles":check.compatible_profiles,
            "simulated_relationships_verified":check.relationships_verified,"physical_blocker_count":check.physical_blockers.len(),
            "simulated_deployment_ready":ready,"replacement_verified":false,
            "scope":"Portable means an independent definition. Reconstruct, reopen and deploy use only simulated storage. Replacement requires independent hardware evidence."}),
        );
        Ok(())
    }
}
