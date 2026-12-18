# rust-programming

A study archive for the Rust language, organized by topic. Each topic is a crate
under `crates/<topic>/`, and each program in it runs on its own. The build is
tuned so a debug binary reads next to its disassembly.

## Layout

```text
Cargo.toml                    [workspace] members, default-members, package metadata, lints, profiles
.cargo/config.toml            xtask alias and codegen flags
rustfmt.toml                  stable Rust Style Guide formatting rules
xtask/                        workspace automation crate (cargo xtask)
    src/                      CLI, manifest, roadmap, fs_util, check, toolchain, error modules
    tests/xtask.rs            integration test suite
crates/
    <topic>/
        Cargo.toml            inherits workspace package metadata and lints
        src/lib.rs            code shared by the topic's programs, optional
        src/bin/<name>.rs     one program
        src/bin/<name>/       one program that needs more than one file
```

Topic crates sit under `crates/<topic>/`, listed in `Cargo.toml` `members`
(under `# examples`, separate from `# tooling` for `xtask`) and grouped by
theme in `.project.toml`, the layout major Rust workspaces like ripgrep,
rust-analyzer and bevy use. `default-members = ["crates/*"]`
keeps bare `cargo build` focused on the study crates while `cargo test --workspace`,
`cargo clippy --workspace` and `cargo fmt --all` cover `xtask` as well.

Inside a topic the `src/bin` convention applies, so a new program is just a new
file, or a directory with `main.rs` when it needs more than one.
`cargo xtask new <topic> [program ...]` creates or extends a topic crate,
inserts `"crates/<topic>"` into `members` (matching a `# <theme>` section if
present, or alphabetically under `# examples`), and when `--theme <name>`
(and optionally `--purpose "..."`) is passed, also registers a new theme and
topic in `.project.toml`.

The automation crate lives under `xtask/` and is wired through `[alias]` in
`.cargo/config.toml` (`cargo run --quiet --locked --package xtask --`), so it
works from any subdirectory in the repository. It rewrites `Cargo.toml` and
`.project.toml` through `toml_edit` instead of matching lines, preserving
comments and formatting, locks `.xtask.lock` in the root during edits, rolls
back partial writes on failure, and supports `--dry-run`. `cargo xtask topics`
lists every known topic, and `cargo xtask check` runs `fmt`, `clippy -D warnings`
and `test` across the whole workspace.

Binary names must be unique across topics, since every target lands in
`target/debug/`. Profiles work only in the root manifest: cargo warns about and
ignores a `[profile]` in a member. `.project.toml` holds the topic roadmap.

## Build and run

```sh
cargo build                    # debug (study crates only: full DWARF, symbols, 1:1 asm)
cargo build --release          # release (opt-level 3, fat LTO, stripped)
cargo gnu build                # build with GNU toolchain (gcc + ld.bfd)
cargo llvm build               # build with LLVM toolchain (clang + ld.lld)
cargo llvm build --release     # release build with LLVM toolchain
cargo run -p format --bin hello_world
cargo xtask check              # fmt --check + clippy -D warnings + test --workspace
cargo xtask new <topic> [program ...] [--theme <name>] [--purpose "<text>"]
cargo xtask topics             # list known topics
ls crates/*/src/bin/           # every program, by topic
```

Neither profile needs an argument or an environment variable. `cargo xtask check`
runs `cargo clippy --workspace --all-targets -- -D warnings` across all crates
(including topic crates and `xtask/`). When a study lesson intentionally
triggers a lint, annotate it with `#[expect(..., reason = "...")]`.

```sh
cargo rustc -p format --bin hello_world -- --emit asm   # assembly
cargo expand -p format --bin hello_world                # macro expansion
```

## Profiles

Debug keeps Rust source and assembly as close to 1:1 as stable rustc allows:
`opt-level = 0`, `codegen-units = 1`, `incremental = false`, `debug = "full"`,
`split-debuginfo = "off"`, `strip = "none"`, `lto = false`, with debug
assertions and overflow checks on. The flags in `.cargo/config.toml` add
`link-dead-code`, so uncalled functions still reach the debug binary;
`relocation-model=static`, so objdump addresses match runtime addresses;
`force-frame-pointers=yes` for accurate unwinding; `dwarf-version=5`; and
`collapse-macro-debuginfo=no` so macro expansions keep source locations in DWARF.

Release targets maximum runtime performance: `opt-level = 3`, `lto = "fat"`,
`codegen-units = 1`, `debug = false`, `strip = "symbols"`, `debug-assertions = false`,
`overflow-checks = false`, and `incremental = false`. It keeps `panic = "unwind"`
so `std::panic::catch_unwind` lessons still work under `--release`. Because
Cargo's `profile-rustflags` is not yet stabilized, `.cargo/config.toml` flags
apply to both profiles: `dwarf-version` and `collapse-macro-debuginfo` are
no-ops when `debug = false`, `lto = "fat"` drops dead code at the IR level, and
for CPU-specific benchmarking you can pass `RUSTFLAGS="-C target-cpu=native"`
on the command line.

Three limits are worth knowing. `#[inline(always)]` is folded even at
`opt-level = 0`; use `#[inline(never)]`, or a one-off `RUSTFLAGS` that repeats
the five flags from `.cargo/config.toml` and adds `-C no-prepopulate-passes`,
since `RUSTFLAGS` replaces `build.rustflags` instead of extending it. Confine
that one-off to debug: next to `link-dead-code` the flag leaves the release
link with undefined symbols, so it cannot be permanent.
Macros expand before code generation and leave limited structure in DWARF, so
read them with `cargo expand`. Sanitizers and `cargo fuzz` need nightly, so on
stable use valgrind for leaks and memory errors.

## Requirements

rustup with the stable toolchain, plus either or both C/linker toolchains:
- GNU: `gcc` and `ld.bfd` (plus `objdump` and `rust-gdb` for inspection)
- LLVM: `clang` and `ld.lld` (plus `llvm-objdump` and `rust-lldb` for inspection)

`cargo gnu <cmd>` and `cargo llvm <cmd>` (aliases for `cargo xtask gnu` and
`cargo xtask llvm`) preserve all codegen flags from `.cargo/config.toml` and
append the selected linker driver and linker. `rust-toolchain.toml` installs
`rustfmt`, `clippy`, `rust-src` and `rust-analyzer` on first use. The first
`cargo xtask` run compiles the tool, which needs Rust 1.89 or newer, and fetches
`toml_edit` from crates.io; topic crates stay minimal and declare shared
dependencies (such as `rand`) under `[workspace.dependencies]` in `Cargo.toml`.
Nothing else is required.

Optional: `gdb` and `lldb` behind `rust-gdb` and `rust-lldb`, `binutils` for
`objdump -dS --demangle` and `readelf`, `perf`, `strace`, `ltrace`, `valgrind`,
`cargo-expand`, `cargo-show-asm`, `mold`, `sccache`.
