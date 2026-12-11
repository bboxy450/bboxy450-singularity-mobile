# Attribution

Project: bboxy450-singularity-mobile — https://github.com/bboxy450/bboxy450-singularity-mobile
Former project name and source origin: bboxy450-term-mobile (https://github.com/bboxy450/bboxy450-term-mobile)
License: bboxy450 Software License 1.0-Draft (`LICENSE`), the same as bboxy450-term.
Policy: https://github.com/bboxy450/bboxy450-term/blob/main/ATTRIBUTION.md

Credit reuse accurately as "Copied from", "Adapted from", "Translated from" or
"Inspired by", naming the project, its canonical URL and the affected source.
Keep upstream notices. Slop respectfully. Keep the credit attached.

The seat screen runs the GUI frontend of
[bboxy450-harness](https://github.com/bboxy450/bboxy450-harness) unchanged, and its
driver (`crates/bboxy450-term-mobile/src/seat.rs`) is adapted from bboxy450-term
`crates/bboxy450-term/src/rich_pane.rs`.
The iPhone transcript's WASM texture composition is adapted from
bboxy450-term `crates/bboxy450-term/src/gpu.rs`.
The Inbox uses the shared UI kit from bboxy450-term. Its native text metrics
cache is adapted from bboxy450-term's `crates/bboxy450-term/src/scene.rs`. The pin workflow was
inspired by its `make bump-harness` target and `scripts/bump-harness.py`.
The formal gate uses its pinned TLC distribution and graph comparison helpers.

The Android package carries the JetBrains Mono OFL-1.1 notice supplied
with the renderer's bundled font. Origin: https://github.com/JetBrains/JetBrainsMono
