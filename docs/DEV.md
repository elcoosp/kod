# KOD development guide

## Prerequisites

- Rust toolchain pinned by `rust-toolchain.toml` (stable, 1.99+)
- Git
- Ollama for local-model testing

## Building and testing

```bash
cargo check --workspace --locked
cargo test --workspace --locked
```

## Local `tuvix` co-development

`kod` depends on `tuvix` by git tag (`v0.15.0`) so a fresh clone and CI
need no sibling checkout. When you are editing `elcoosp/tuvix` locally,
you can point the build at your sibling checkout without editing
`Cargo.toml`:

```bash
# From the kod repo root, with ../tuvix checked out beside it:
cargo check --workspace --config \
  'patch."https://github.com/elcoosp/tuvix".tuvix.path="../tuvix/crates/tuvix"'
```

Or use the recipe:

```bash
just dev-tuvix check --workspace
```

The commented `[patch."https://github.com/elcoosp/tuvix"]` block in
`.cargo/config.toml` documents the same override for an editor or a
persistent local setup. Never commit the override: CI must keep building
from the tagged git dependency.
