use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process;

use crate::error::{Result, cannot, fail};

const LOCK_FILE: &str = ".xtask.lock";
const LOCK_ATTEMPTS: u32 = 64;

pub struct Lock {
    path: PathBuf,
    _file: File,
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
fn still_at(path: &Path, file: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(path), file.metadata()) {
        (Ok(named), Ok(held)) => named.dev() == held.dev() && named.ino() == held.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn still_at(path: &Path, _file: &File) -> bool {
    fs::metadata(path).is_ok()
}

pub fn take_lock(root: &Path) -> Result<Lock> {
    let path = root.join(LOCK_FILE);
    let mut waited = false;
    for _ in 0..LOCK_ATTEMPTS {
        let (file, created) = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => (file, true),
            Err(cause) if cause.kind() == ErrorKind::AlreadyExists => match File::open(&path) {
                Ok(file) => (file, false),
                Err(cause) if cause.kind() == ErrorKind::NotFound => continue,
                Err(cause) => return Err(cannot("open", &path, cause)),
            },
            Err(cause) => return Err(cannot("create", &path, cause)),
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                if !waited {
                    eprintln!("xtask: waiting for another xtask run to finish");
                    waited = true;
                }
                file.lock().map_err(|cause| cannot("lock", &path, cause))?;
            }
            Err(TryLockError::Error(_)) if created => {}
            Err(TryLockError::Error(_)) => {
                return fail(format!(
                    "another xtask run holds {}, delete it if no xtask is running",
                    path.display()
                ));
            }
        }
        if !still_at(&path, &file) {
            continue;
        }
        if created {
            let _ = writeln!(&file, "{}", process::id());
        }
        return Ok(Lock { path, _file: file });
    }
    fail(format!(
        "cannot take {} after {LOCK_ATTEMPTS} attempts",
        path.display()
    ))
}

pub fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

pub fn reject_symlink(path: &Path, root: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => fail(format!(
            "{} is a symlink, which would write outside the repository",
            relative(path, root)
        )),
        _ => Ok(()),
    }
}

pub fn reject_occupied(path: &Path, root: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.file_type().is_dir() => fail(format!(
            "{} exists and is not a directory",
            relative(path, root)
        )),
        _ => Ok(()),
    }
}

#[derive(Default)]
pub struct Created(pub Vec<PathBuf>);

impl Created {
    pub fn file(&mut self, path: &Path, body: &str) -> Result<()> {
        let missing: Vec<&Path> = path
            .ancestors()
            .skip(1)
            .take_while(|dir| fs::symlink_metadata(dir).is_err())
            .collect();
        for dir in missing.into_iter().rev() {
            match fs::create_dir(dir) {
                Ok(()) => self.0.push(dir.to_path_buf()),
                Err(cause) if cause.kind() == ErrorKind::AlreadyExists => {}
                Err(cause) => return Err(cannot("create", dir, cause)),
            }
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|cause| cannot("write", path, cause))?;
        self.0.push(path.to_path_buf());
        file.write_all(body.as_bytes())
            .map_err(|cause| cannot("write", path, cause))
    }

    pub fn undo(self) -> Vec<PathBuf> {
        self.0
            .into_iter()
            .rev()
            .filter(|path| {
                let removed = if path.is_dir() {
                    fs::remove_dir(path)
                } else {
                    fs::remove_file(path)
                };
                removed.is_err()
            })
            .collect()
    }
}

#[cfg(unix)]
fn hard_linked(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.nlink() > 1
}

#[cfg(not(unix))]
fn hard_linked(_metadata: &fs::Metadata) -> bool {
    false
}

pub fn replace_file(path: &Path, body: &[u8]) -> Result<()> {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let metadata = fs::metadata(&path).map_err(|cause| cannot("read", &path, cause))?;
    if metadata.permissions().readonly() {
        return fail(format!("{} is read-only", path.display()));
    }
    if hard_linked(&metadata) {
        return fs::write(&path, body).map_err(|cause| cannot("write", &path, cause));
    }

    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Cargo.toml");

    for attempt in 0..64u32 {
        let temporary = directory.join(format!(".{name}.xtask.{}.{attempt}", process::id()));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(cause) if cause.kind() == ErrorKind::AlreadyExists => continue,
            Err(cause) => return Err(cannot("create", &temporary, cause)),
        };
        let written = file
            .write_all(body)
            .and_then(|()| file.set_permissions(metadata.permissions()))
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(cause) = written {
            let _ = fs::remove_file(&temporary);
            return Err(cannot("write", &temporary, cause));
        }
        return fs::rename(&temporary, &path).map_err(|cause| {
            let _ = fs::remove_file(&temporary);
            cannot("replace", &path, cause)
        });
    }
    fail(format!(
        "cannot create a temporary file beside {}",
        path.display()
    ))
}
