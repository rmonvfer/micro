# Contributing

Keep each pull request focused, include tests for changed behavior, and update user documentation in the same change. Discuss a subsystem replacement before implementing it.

## Development setup

Rust uses the toolchain pinned in `rust-toolchain.toml`. Build the workspace with:

```bash
cargo build --workspace
```

Building, testing, and running micro need no JavaScript runtime. Bun is used only by `scripts/generate-models.ts`, which regenerates the bundled model catalog.

On macOS, building the desktop app in `micro-app`, and so the whole workspace, also requires Zig `0.15.2`.

## Checks

Run the same Rust checks as CI:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo doc --workspace --no-deps
```

On macOS, also verify the desktop app crate (`micro-app`):

```bash
cargo check -p micro-app --all-targets --features dev-control
cargo clippy -p micro-app --all-targets --features dev-control -- -D warnings
cargo test -p micro-app --features dev-control
```

Documentation uses mdBook 0.5.4. Run `mdbook build` after changing `docs/` or `book.toml`, and check links and rendered tables in the generated book.

## Pull requests

Describe the user-visible change, the checks you ran, and any platform-specific coverage that remains. Keep local runtime data and unrelated generated files out of the commit. Add an entry under `Unreleased` in `CHANGELOG.md` for behavior users will notice.
