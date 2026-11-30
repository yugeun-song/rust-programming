# rust-programming

A study archive for the Rust language, organized by topic. Each topic is a
crate at the repository root, and each program in it runs on its own.

- Read `README.md` first. It covers the layout, the two build profiles and
  their limits, and the build, test and lint commands. `.project.toml` holds
  the topic roadmap: each planned topic's group, name and purpose, in study
  order.
- A new program is a new file in `<topic>/src/bin/`. A new topic also needs
  its own `Cargo.toml` and an entry in `members`.
  `./scaffold <topic> [program ...]` writes both, and it warns when the
  topic is not in the roadmap.
- Binary names must be unique across topics. Profiles and codegen flags live
  only in the root `Cargo.toml` and in `.cargo/config.toml`.
- Format with `cargo fmt --all`, then check with
  `cargo clippy --workspace --all-targets` and `cargo test --workspace`.
  `tools/scaffold` has its own suite:
  `cargo test --manifest-path tools/scaffold/Cargo.toml`.
- Clippy runs without `-D warnings` on purpose: a study program may break a
  style lint where its lesson calls for it. The code under `tools/scaffold`
  is held to `-D warnings`.
