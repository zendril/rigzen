# Rigzen development

Read README.md and docs/roadmap.md first. Keep shared analysis in rigzen-core. Use the same validation for CLI and MCP. Keep startup, tests and builds offline with respect to hardware.

This is a public repository. Use synthetic fixtures only. Keep personal rig profiles, recipes, identifiers, captured bytes, backups, credentials and audio out of Git, issues and CI logs. Do not introduce a dependency on another local checkout.

Never open hardware without an explicit request for that operation. Never promote a snapshot into evidence of a saved preset. A passed offline test is not a hardware or listening result.

Run cargo fmt --all --check, cargo clippy --locked --workspace --all-targets -- -D warnings and cargo test --locked --workspace before committing. Update the roadmap only when the relevant behavior is verified.
