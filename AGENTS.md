# Rigzen development

Read README.md and docs/roadmap.md first. Keep shared analysis in rigzen-core. Use the same validation for CLI and MCP. Keep startup, tests and builds offline with respect to hardware.

## Product goal

Help a player describe a sound to an AI assistant, audition it on a Quad Cortex (QC), refine it in conversation and explicitly save the result. Keep one human-readable YAML or JSON definition in the player's private library. The QC must work on its own. Extend the same workflow to the H90 separately.

When choosing the next task, start with the [interactive acceptance test](docs/roadmap.md#ai-tone-creation-and-iteration). Identify the player action it enables or the specific blocker it removes.

- Make supported sounds data-driven. Expose available models, controls, units, ranges, defaults and scene support to the assistant. A new combination of supported settings should need no preset-specific code.
- Keep revisions on one authorized working grid. Compare the last applied definition, the requested revision and fresh device state. Write only the necessary changes. Preserve unrelated manual edits and stop on conflicts. A matching revision must cause zero device writes.
- Keep necessary backups, readbacks and recovery records internal and private. Routine adjustments should require no preset copies, manual exports or helper scripts. Keep saving separate from auditioning.
- Test reusable operations and failure cases with synthetic inputs. Defer extra preset reproductions, packaging, reports and editor research unless requested or needed to resolve a concrete blocker. Report the capability gained and what still needs device or listening evidence.

## Development safeguards

This is a public repository. Use synthetic fixtures only. Keep personal rig profiles, recipes, identifiers, captured bytes, backups, credentials and audio out of Git, issues and CI logs. Do not introduce a dependency on another local checkout.

Never open hardware without an explicit request for that operation. Never promote a snapshot into evidence of a saved preset. A passed offline test is not a hardware or listening result.

Run cargo fmt --all --check, cargo clippy --locked --workspace --all-targets -- -D warnings and cargo test --locked --workspace before committing. Update the roadmap only when the relevant behavior is verified.
