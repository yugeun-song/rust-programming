use std::path::Path;
use std::process::Command;

use crate::error::{Result, fail, failure};

const STEPS: &[&[&str]] = &[
    &["fmt", "--all", "--", "--check"],
    &[
        "clippy",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ],
    &["test", "--workspace"],
];

pub fn run_check(root: &Path) -> Result<()> {
    for args in STEPS {
        eprintln!("==> cargo {}", args.join(" "));
        let status = Command::new("cargo")
            .args(*args)
            .current_dir(root)
            .status()
            .map_err(|cause| failure(format!("cannot run cargo {}: {cause}", args.join(" "))))?;
        if !status.success() {
            return fail(format!("cargo {} failed", args.join(" ")));
        }
    }
    Ok(())
}
