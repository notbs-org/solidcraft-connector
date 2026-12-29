# Working in the SolidCraft connector

Brings SolidCraft assemblies into [Not Another Business System](https://github.com/notbs-org/core). The
[project rules](https://github.com/notbs-org/core/blob/main/AGENTS.md) apply here too.

- **Optional.** NABS works without this program and SolidCraft too. No service in NABS, no database,
  no state of its own: what is new or changed is always asked from NABS.
- **Published interfaces only.** NABS over its HTTP API, SolidCraft over `solidcraft-cli`,
  its control channel and its plugin interface. If
  something is missing there, write it into [docs/requirements.md](docs/requirements.md) instead of
  working around it.
- **People decide.** Reading and previews change nothing. An import, an upload and writing into a
  design each need a person's yes. Releasing happens in NABS.
- **NABS owns the commercial facts**, SolidCraft the engineering facts. Never send prices,
  suppliers or lead times. See [docs/mapping.md](docs/mapping.md).
- **Layers.** `solidcraft.rs` ends at the types in `cad.rs`; `mapping.rs`, `sync.rs` and `costs.rs`
  know no CAD system. Another CAD system is another reader, not another branch in the mapping.
- Every text a person reads exists in German and English. No AI is needed for anything.
- No panics, no `unsafe`. Exact decimals. Synthetic data only, never a production NABS.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
(cd panel && cargo fmt --check && PANEL_MANIFEST=$PWD/plugin.json cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings)
python3 tests/real.py   # needs SolidCraft and a NABS test instance, see the file
```

CI runs all but the last. Say in the pull request whether you ran the last one. User-visible changes
get one line `Changelog: <one plain sentence>` in the pull request. No process documents, evidence
files or run logs in the repository.
