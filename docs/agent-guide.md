# rust-programming

A study archive for the Rust language, organized by topic. Each topic is a crate
under `crates/<topic>/`, and each program in it runs on its own.

- `README.md` covers the layout, the two build profiles and
  their limits, and the build, test and lint commands. `.project.toml` holds
  the topic roadmap: each planned topic's group (theme), name and purpose, in
  study order.
- A new program is a new file in `crates/<topic>/src/bin/`. A new topic also
  needs its own `Cargo.toml` (inheriting `[workspace.package]` and
  `[workspace.lints]`) and an entry in `members`.
  `cargo xtask new <topic> [program ...]` writes both and places the entry
  under the topic's `# <theme>` section in `Cargo.toml`. Pass `--theme <name>`
  (and optionally `--purpose "<text>"`) to create a new theme and register the
  topic in `.project.toml` at the same time.
- `xtask/` is a member of the root workspace (excluded from bare `cargo build`
  via `default-members = ["crates/*"]`) and runs from any subdirectory through
  `cargo xtask`. `cargo gnu <cmd>` and `cargo llvm <cmd>` run Cargo with the
  GNU (`gcc` + `ld.bfd`) or LLVM (`clang` + `ld.lld`) linker toolchain while
  preserving `.cargo/config.toml` codegen flags.
- Binary names must be unique across topics. Workspace package metadata, lints,
  profiles and codegen flags live only in the root `Cargo.toml` and in
  `.cargo/config.toml`.
- Format with `cargo fmt --all`, then verify the whole workspace (including
  `xtask`) with `cargo xtask check` (runs `fmt --check`, `clippy -D warnings`
  and `test --workspace`). Prefer `#[expect(..., reason = "...")]` when a study
  lesson intentionally triggers a lint.
