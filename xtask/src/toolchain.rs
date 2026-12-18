use std::path::Path;
use std::process::Command;

use crate::error::{Error, Result, failure};
use crate::manifest::read_document;

const RUSTFLAGS_SEPARATOR: &str = "\x1f";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toolchain {
    Gnu,
    Llvm,
}

impl Toolchain {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gnu => "gnu",
            Self::Llvm => "llvm",
        }
    }

    fn linker_flags(self) -> &'static [&'static str] {
        match self {
            Self::Gnu => &["-C", "linker=gcc", "-C", "link-arg=-fuse-ld=bfd"],
            Self::Llvm => &["-C", "linker=clang", "-C", "link-arg=-fuse-ld=lld"],
        }
    }
}

fn base_rustflags(root: &Path) -> Result<Vec<String>> {
    let config_path = root.join(".cargo").join("config.toml");
    if !config_path.is_file() {
        return Ok(Vec::new());
    }
    let doc = read_document(&config_path)?;
    let Some(array) = doc
        .get("build")
        .and_then(|build| build.get("rustflags"))
        .and_then(|flags| flags.as_array())
    else {
        return Ok(Vec::new());
    };
    array
        .iter()
        .map(|value| {
            value.as_str().map(str::to_owned).ok_or_else(|| {
                failure(format!(
                    "{} has a build.rustflags entry that is not a string",
                    config_path.display()
                ))
            })
        })
        .collect()
}

pub fn run_with_toolchain(root: &Path, toolchain: Toolchain, cargo_args: &[String]) -> Result<()> {
    let mut flags = base_rustflags(root)?;
    flags.extend(toolchain.linker_flags().iter().map(|s| (*s).to_owned()));
    let encoded = flags.join(RUSTFLAGS_SEPARATOR);

    let status = Command::new("cargo")
        .args(cargo_args)
        .env("CARGO_ENCODED_RUSTFLAGS", encoded)
        .status()
        .map_err(|cause| {
            failure(format!(
                "cannot run cargo with {} toolchain: {cause}",
                toolchain.name()
            ))
        })?;
    if !status.success() {
        let code = status
            .code()
            .and_then(|c| u8::try_from(c).ok())
            .filter(|&c| c != 0)
            .unwrap_or(1);
        return Err(Error {
            message: String::new(),
            code,
        });
    }
    Ok(())
}
