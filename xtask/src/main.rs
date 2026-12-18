mod check;
mod error;
mod fs_util;
mod manifest;
mod roadmap;
mod toolchain;

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use toml_edit::Item;

use crate::error::{Error, Result, cannot, emit, fail, failure, nearest, warn};
use crate::fs_util::{Created, reject_occupied, reject_symlink, relative, replace_file, take_lock};
use crate::manifest::{
    CRATES_DIR, as_member, find_root, insert_member, load, member_names, member_path,
    read_document, styled,
};
use crate::roadmap::{roadmap_entries, topic_group, upsert_roadmap_topic};
use crate::toolchain::Toolchain;

const USAGE: &str = "\
Usage:
  cargo xtask new <topic> [program ...] [options]
  cargo xtask topics
  cargo xtask check
  cargo xtask gnu <cargo-command> [args ...]
  cargo xtask llvm <cargo-command> [args ...]
  cargo xtask help

Creates a topic crate under crates/<topic>, or adds programs to one that is
already there. The manifest is written by hand rather than by cargo new, so a
topic named after a Rust keyword works too: cargo new rejects struct, enum,
trait, async and unsafe, while a hand-written manifest builds them. Programs in
such a topic reach its --lib library through a raw identifier, r#enum::name.

Commands:
  new <topic> [program ...]   create or extend a topic crate
  topics                      print the known topic names, one per line
  check                       run fmt, clippy (-D warnings) and tests across the workspace
  gnu <cargo-args ...>        run cargo using the GNU linker toolchain (gcc + ld.bfd)
  llvm <cargo-args ...>       run cargo using the LLVM linker toolchain (clang + ld.lld)
  help                        this text

Options for `new`:
  --theme <name>     theme group for .project.toml and Cargo.toml section headers
  --purpose <text>   short description stored in .project.toml with --theme
  -d, --dir <name>   a program spanning several files, as src/bin/<name>/main.rs
  -l, --lib          add src/lib.rs, for code shared by the topic's programs
  -n, --dry-run      print the plan and write nothing
  -h, --help         this text

Layout `new` writes, which is the one README.md documents:

  crates/<topic>/Cargo.toml          inherits workspace package metadata and lints
  crates/<topic>/src/lib.rs          optional, shared by the topic's programs
  crates/<topic>/src/bin/<name>.rs   one program, needs a main
  crates/<topic>/src/bin/<name>/     one program spanning several files
      main.rs                        the crate root of that program
                                     siblings go beside it with mod

Examples:
  cargo xtask new ownership move_semantics clone_vs_copy
  cargo xtask new lifetime elision --dir bounds --lib
  cargo xtask new http_server router --theme web --purpose \"Minimal HTTP server\"
  cargo xtask new borrow --dry-run
  cargo xtask topics
  cargo xtask check
  cargo gnu build
  cargo llvm build --release
  cargo llvm run -p format --bin hello_world
";

const PROGRAM_STUB: &str = "fn main() {}\n";
const NAME_LIMIT: usize = 64;
const SUBCOMMANDS: &[&str] = &["new", "topics", "check", "gnu", "llvm", "help"];
const LONG_OPTIONS: &[&str] = &[
    "--theme",
    "--purpose",
    "--dir",
    "--lib",
    "--dry-run",
    "--help",
];
const SHORT_OPTIONS: &str = "dlnh";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !error.message.is_empty() {
                eprintln!("xtask: {error}");
            }
            ExitCode::from(error.code)
        }
    }
}

struct Args {
    topic: String,
    theme: Option<String>,
    purpose: Option<String>,
    flat: Vec<String>,
    dirs: Vec<String>,
    lib: bool,
    dry_run: bool,
}

enum Request {
    Handled,
    Topics,
    Check,
    Toolchain(Toolchain, Vec<String>),
    Create(Args),
}

fn text_argument(raw: OsString) -> Result<String> {
    raw.into_string().map_err(|raw| {
        failure(format!(
            "argument {} is not valid UTF-8",
            raw.to_string_lossy()
        ))
    })
}

fn option_hint(arg: &str) -> Option<String> {
    let (name, value) = arg
        .split_once('=')
        .map_or((arg, None), |(name, value)| (name, Some(value)));
    if name.starts_with("--") {
        return match value {
            Some(value) if matches!(name, "--dir" | "--theme" | "--purpose") => Some(format!(
                "the value goes in the next argument: {name} {}",
                if value.is_empty() { "<value>" } else { value }
            )),
            Some(_) if LONG_OPTIONS.contains(&name) => Some(format!("{name} takes no value")),
            _ => nearest(name, LONG_OPTIONS.iter().copied())
                .map(|near| format!("did you mean {near}?")),
        };
    }
    if arg.len() > 2 && arg[1..].chars().all(|c| SHORT_OPTIONS.contains(c)) {
        let separated: Vec<String> = arg[1..].chars().map(|c| format!("-{c}")).collect();
        return Some(format!(
            "short options are given one at a time: {}",
            separated.join(" ")
        ));
    }
    nearest(arg, LONG_OPTIONS.iter().copied()).map(|near| format!("did you mean {near}?"))
}

fn unknown_option(arg: &str) -> Error {
    let hint = option_hint(arg).unwrap_or_else(|| "see --help".to_owned());
    failure(format!("unknown option {arg}, {hint}"))
}

fn parse_no_arg_subcommand(
    name: &str,
    rest: &mut impl Iterator<Item = OsString>,
    request: Request,
) -> Result<Request> {
    if let Some(extra) = rest.next() {
        let extra = text_argument(extra)?;
        if matches!(extra.as_str(), "-h" | "--help") {
            emit(USAGE)?;
            return Ok(Request::Handled);
        }
        return fail(format!("{name} takes no arguments, found {extra}"));
    }
    Ok(request)
}

fn parse_toolchain_subcommand(
    toolchain: Toolchain,
    rest: &mut impl Iterator<Item = OsString>,
) -> Result<Request> {
    let args: Vec<String> = rest.map(text_argument).collect::<Result<_>>()?;
    if args.is_empty() {
        eprint!("{USAGE}");
        return Err(Error {
            message: String::new(),
            code: 2,
        });
    }
    if matches!(args[0].as_str(), "-h" | "--help") {
        emit(USAGE)?;
        return Ok(Request::Handled);
    }
    Ok(Request::Toolchain(toolchain, args))
}

fn parse_args() -> Result<Request> {
    let mut rest = env::args_os().skip(1);
    let Some(first) = rest.next() else {
        eprint!("{USAGE}");
        return Err(Error {
            message: String::new(),
            code: 2,
        });
    };
    let command = text_argument(first)?;
    match command.as_str() {
        "help" | "-h" | "--help" => {
            emit(USAGE)?;
            return Ok(Request::Handled);
        }
        "topics" => return parse_no_arg_subcommand("topics", &mut rest, Request::Topics),
        "check" => return parse_no_arg_subcommand("check", &mut rest, Request::Check),
        "gnu" => return parse_toolchain_subcommand(Toolchain::Gnu, &mut rest),
        "llvm" => return parse_toolchain_subcommand(Toolchain::Llvm, &mut rest),
        "new" => {}
        other => {
            let hint = nearest(other, SUBCOMMANDS.iter().copied())
                .map(|near| format!(", did you mean {near}?"))
                .unwrap_or_else(|| {
                    ", expected 'new', 'topics', 'check', 'gnu', 'llvm', or 'help'".to_owned()
                });
            return fail(format!("unknown subcommand '{other}'{hint}"));
        }
    }

    let mut topic = None;
    let mut theme = None;
    let mut purpose = None;
    let mut flat = Vec::new();
    let mut dirs = Vec::new();
    let mut lib = false;
    let mut dry_run = false;

    while let Some(raw) = rest.next() {
        let arg = text_argument(raw)?;
        match arg.as_str() {
            "-h" | "--help" => {
                emit(USAGE)?;
                return Ok(Request::Handled);
            }
            "-n" | "--dry-run" => dry_run = true,
            "-l" | "--lib" => lib = true,
            "--theme" => match rest.next().map(text_argument).transpose()? {
                Some(name) if !name.starts_with('-') => theme = Some(name),
                Some(next) => return fail(format!("{arg} needs a name, found {next}")),
                None => return fail(format!("{arg} needs a name")),
            },
            "--purpose" => match rest.next().map(text_argument).transpose()? {
                Some(text) if !text.starts_with('-') => purpose = Some(text),
                Some(next) => return fail(format!("{arg} needs text, found {next}")),
                None => return fail(format!("{arg} needs text")),
            },
            "-d" | "--dir" => match rest.next().map(text_argument).transpose()? {
                Some(name) if !name.starts_with('-') => dirs.push(name),
                Some(next) => return fail(format!("{arg} needs a name, found {next}")),
                None => return fail(format!("{arg} needs a name")),
            },
            _ if arg.starts_with('-') => return Err(unknown_option(&arg)),
            _ if topic.is_none() => topic = Some(arg),
            _ => flat.push(arg),
        }
    }

    let Some(topic) = topic else {
        eprint!("{USAGE}");
        return Err(Error {
            message: String::new(),
            code: 2,
        });
    };
    if purpose.is_some() && theme.is_none() {
        return fail("--purpose requires --theme <name>");
    }
    Ok(Request::Create(Args {
        topic,
        theme,
        purpose,
        flat,
        dirs,
        lib,
        dry_run,
    }))
}

fn check_name(kind: &str, name: &str) -> Result<()> {
    let mut chars = name.chars();
    let shaped = matches!(chars.next(), Some(first) if first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !shaped {
        return fail(format!("{kind} '{name}' must match ^[a-z][a-z0-9_]*$"));
    }
    if name.len() > NAME_LIMIT {
        return fail(format!(
            "{kind} '{name}' is longer than {NAME_LIMIT} characters"
        ));
    }
    Ok(())
}

fn crate_dirs(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    let crates_root = root.join(CRATES_DIR);
    if !crates_root.is_dir() {
        return Ok(Vec::new());
    }
    let mut dirs = Vec::new();
    let entries =
        fs::read_dir(&crates_root).map_err(|cause| cannot("read", &crates_root, cause))?;
    for entry in entries {
        let dir = entry
            .map_err(|cause| cannot("read", &crates_root, cause))?
            .path();
        if !dir.join("Cargo.toml").is_file() {
            continue;
        }
        if let Some(topic) = dir.file_name().and_then(|name| name.to_str()) {
            dirs.push((topic.to_string(), dir));
        }
    }
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(dirs)
}

fn topic_names(root: &Path) -> Result<Vec<String>> {
    let mut names = BTreeSet::new();
    for (topic, _) in crate_dirs(root)? {
        names.insert(topic);
    }
    names.extend(roadmap_entries(root).into_iter().map(|entry| entry.name));
    Ok(names.into_iter().collect())
}

fn taken_bins(root: &Path) -> Result<BTreeSet<String>> {
    let mut bins = BTreeSet::new();
    bins.insert("xtask".to_string());

    for (_, dir) in crate_dirs(root)? {
        let manifest = dir.join("Cargo.toml");
        let doc = match read_document(&manifest) {
            Ok(doc) => doc,
            Err(error) => {
                warn(format!(
                    "the binary names in {} are not checked\n  note: {error}",
                    relative(&manifest, root)
                ));
                continue;
            }
        };
        let package = doc
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(Item::as_str);
        if let Some(package) = package
            && dir.join("src").join("main.rs").is_file()
        {
            bins.insert(package.to_string());
        }
        if let Some(tables) = doc.get("bin").and_then(Item::as_array_of_tables) {
            for table in tables {
                if let Some(name) = table.get("name").and_then(Item::as_str) {
                    bins.insert(name.to_string());
                }
            }
        }

        let autobins = doc
            .get("package")
            .and_then(|package| package.get("autobins"))
            .and_then(Item::as_bool)
            .unwrap_or(true);
        if !autobins {
            continue;
        }
        let Ok(programs) = fs::read_dir(dir.join("src").join("bin")) else {
            continue;
        };
        for program in programs.flatten() {
            let path = program.path();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    bins.insert(stem.to_string());
                }
            } else if path.is_dir()
                && path.join("main.rs").is_file()
                && let Some(name) = path.file_name().and_then(|name| name.to_str())
            {
                bins.insert(name.to_string());
            }
        }
    }
    Ok(bins)
}

fn run() -> Result<()> {
    match parse_args()? {
        Request::Handled => Ok(()),
        Request::Topics => {
            let root = find_root()?;
            let mut text = String::new();
            for name in topic_names(&root)? {
                text.push_str(&name);
                text.push('\n');
            }
            emit(&text)
        }
        Request::Check => {
            let root = find_root()?;
            check::run_check(&root)
        }
        Request::Toolchain(selected, cargo_args) => {
            let root = find_root()?;
            toolchain::run_with_toolchain(&root, selected, &cargo_args)
        }
        Request::Create(args) => create(&args),
    }
}

struct Plan {
    is_new: bool,
    files: Vec<(PathBuf, String)>,
    programs: Vec<String>,
}

impl Plan {
    fn make(args: &Args, root: &Path, registered: bool) -> Result<Self> {
        let crates_dir = root.join(CRATES_DIR);
        let topic_dir = crates_dir.join(&args.topic);
        let topic_manifest = topic_dir.join("Cargo.toml");
        reject_symlink(&crates_dir, root)?;
        reject_occupied(&crates_dir, root)?;
        reject_symlink(&topic_dir, root)?;
        reject_occupied(&topic_dir, root)?;
        reject_symlink(&topic_manifest, root)?;
        let is_new = !topic_manifest.is_file();

        let mut flat = args.flat.clone();
        if flat.is_empty() && args.dirs.is_empty() {
            if is_new && !args.lib {
                flat.push(args.topic.clone());
            } else if !is_new && !args.lib && registered {
                return fail(format!(
                    "{} already exists, name a program to add or pass --lib",
                    args.topic
                ));
            }
        }

        let programs: Vec<String> = flat.iter().chain(&args.dirs).cloned().collect();
        for name in &programs {
            check_name("program", name)?;
        }
        for (i, name) in programs.iter().enumerate() {
            if programs[..i].contains(name) {
                return fail(format!("program '{name}' given twice"));
            }
        }
        let taken = taken_bins(root)?;
        for name in &programs {
            if taken.contains(name) {
                return fail(format!(
                    "binary name '{name}' is already taken in this workspace"
                ));
            }
        }

        let bin = topic_dir.join("src").join("bin");
        let mut files = Vec::new();
        if is_new {
            if topic_manifest.exists() {
                return fail(format!(
                    "{} exists and is not a regular file",
                    relative(&topic_manifest, root)
                ));
            }
            files.push((
                topic_manifest,
                format!(
                    "[package]\nname = \"{}\"\nversion.workspace = true\nedition.workspace = true\npublish.workspace = true\n\n[lints]\nworkspace = true\n",
                    args.topic
                ),
            ));
        }
        if args.lib {
            files.push((topic_dir.join("src").join("lib.rs"), "\n".to_string()));
        }
        for name in &flat {
            files.push((bin.join(format!("{name}.rs")), PROGRAM_STUB.to_string()));
        }
        for name in &args.dirs {
            files.push((bin.join(name).join("main.rs"), PROGRAM_STUB.to_string()));
        }
        for (path, _) in &files {
            if fs::symlink_metadata(path).is_ok() {
                return fail(format!("{} already exists", relative(path, root)));
            }
            for dir in path
                .ancestors()
                .skip(1)
                .take_while(|dir| *dir != topic_dir.as_path())
            {
                reject_symlink(dir, root)?;
            }
        }
        for name in &args.dirs {
            let path = bin.join(name);
            if fs::symlink_metadata(&path).is_ok() {
                return fail(format!("{} already exists", relative(&path, root)));
            }
        }

        Ok(Self {
            is_new,
            files,
            programs,
        })
    }
}

fn warn_roadmap(entries: &[roadmap::RoadmapEntry], topic: &str) {
    if entries.is_empty() || entries.iter().any(|entry| entry.name == topic) {
        return;
    }
    let names = entries.iter().map(|entry| entry.name.as_str());
    match nearest(topic, names) {
        Some(near) => warn(format!(
            "{topic} is not in the .project.toml roadmap, did you mean {near}?"
        )),
        None => warn(format!("{topic} is not in the .project.toml roadmap")),
    }
}

fn verify(root: &Path, member: &str, plan: &Plan, manifest: &Path, edited: bool) -> Result<()> {
    for (path, _) in &plan.files {
        if !path.exists() {
            return fail(format!("{} was not written", relative(path, root)));
        }
    }
    if edited
        && !member_names(&read_document(manifest)?, manifest)?
            .iter()
            .any(|entry| entry == member)
    {
        return fail(format!(
            "{} still does not list \"{member}\" in workspace.members",
            relative(manifest, root)
        ));
    }
    Ok(())
}

fn execute(
    root: &Path,
    member: &str,
    plan: &Plan,
    manifest: &Path,
    manifest_bytes: Option<&[u8]>,
    roadmap_bytes: Option<&[u8]>,
) -> Result<()> {
    let roadmap_path = root.join(".project.toml");
    let mut created = Created::default();
    let outcome = plan
        .files
        .iter()
        .try_for_each(|(path, body)| created.file(path, body))
        .and_then(|()| manifest_bytes.map_or(Ok(()), |bytes| replace_file(manifest, bytes)))
        .and_then(|()| roadmap_bytes.map_or(Ok(()), |bytes| replace_file(&roadmap_path, bytes)))
        .and_then(|()| verify(root, member, plan, manifest, manifest_bytes.is_some()));
    outcome.map_err(|mut error| {
        let wrote = !created.0.is_empty();
        let leftovers = created.undo();
        if wrote && leftovers.is_empty() {
            error
                .message
                .push_str("\n  note: the files written before the failure were removed again");
        }
        for path in leftovers {
            let _ = write!(
                error.message,
                "\n  note: {} could not be removed",
                relative(&path, root)
            );
        }
        error
    })
}

fn report(
    root: &Path,
    topic: &str,
    member: &str,
    plan: &Plan,
    edited_manifest: bool,
    edited_roadmap: bool,
    theme: Option<&str>,
) -> String {
    let mut text = String::new();
    for (path, _) in &plan.files {
        let _ = writeln!(text, "  write  {}", relative(path, root));
    }
    if edited_manifest {
        let _ = writeln!(text, "  edit   Cargo.toml, adding \"{member}\" to members");
    }
    if edited_roadmap && let Some(theme) = theme {
        let _ = writeln!(
            text,
            "  edit   .project.toml, registering \"{topic}\" under \"{theme}\""
        );
    }
    text.push_str("\nnext:\n");
    for name in &plan.programs {
        let _ = writeln!(text, "  cargo run -p {topic} --bin {name}");
    }
    text.push_str("  cargo xtask check\n");
    text
}

fn create(args: &Args) -> Result<()> {
    check_name("topic", &args.topic)?;
    if args.topic == "xtask" {
        return fail("topic 'xtask' is reserved for the workspace automation crate");
    }
    if let Some(theme) = &args.theme {
        check_name("theme", theme)?;
    }

    let root = find_root()?;
    let _lock = take_lock(&root)?;

    let manifest_path = root.join("Cargo.toml");
    let (mut doc, style) = load(&manifest_path)?;
    let members = member_names(&doc, &manifest_path)?;
    if fs::metadata(&manifest_path).is_ok_and(|metadata| metadata.permissions().readonly()) {
        return fail(format!("{} is read-only", relative(&manifest_path, &root)));
    }

    let entries = roadmap_entries(&root);
    let effective_theme: Option<String> = match (&args.theme, topic_group(&entries, &args.topic)) {
        (Some(requested), Some(existing)) if requested != existing => {
            return fail(format!(
                "topic '{}' is already in .project.toml under group '{existing}', not '{requested}'",
                args.topic
            ));
        }
        (Some(requested), _) => Some(requested.clone()),
        (None, Some(existing)) => Some(existing.to_owned()),
        (None, None) => None,
    };

    let roadmap_bytes = if let Some(requested_theme) = &args.theme {
        upsert_roadmap_topic(&root, requested_theme, &args.topic, args.purpose.as_deref())?
    } else {
        None
    };

    let member = member_path(&args.topic);
    let registered = members
        .iter()
        .any(|entry| as_member(entry) == member.as_str());
    let plan = Plan::make(args, &root, registered)?;
    if plan.files.is_empty() && registered {
        return fail(format!("{} is already set up, nothing to do", args.topic));
    }

    let action = match (plan.is_new, registered) {
        (true, _) => "creating topic",
        (false, false) => "registering topic",
        (false, true) => "extending topic",
    };
    let mut header = format!("{action} {} ({member})\n", args.topic);
    if args.dry_run {
        header.push_str("xtask: dry run, nothing is written\n");
    }
    emit(&header)?;
    if plan.is_new && args.theme.is_none() {
        warn_roadmap(&entries, &args.topic);
    }

    let manifest_bytes = if registered {
        None
    } else {
        insert_member(
            &mut doc,
            &member,
            effective_theme.as_deref(),
            args.theme.is_some(),
        )?;
        Some(styled(&doc.to_string(), &style))
    };
    if !args.dry_run {
        execute(
            &root,
            &member,
            &plan,
            &manifest_path,
            manifest_bytes.as_deref(),
            roadmap_bytes.as_deref(),
        )?;
    }
    emit(&report(
        &root,
        &args.topic,
        &member,
        &plan,
        manifest_bytes.is_some(),
        roadmap_bytes.is_some(),
        effective_theme.as_deref(),
    ))
}
