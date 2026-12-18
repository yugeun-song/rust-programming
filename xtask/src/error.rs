use std::fmt;
use std::io::{self, ErrorKind, Write as _};
use std::path::Path;

#[derive(Debug)]
pub struct Error {
    pub message: String,
    pub code: u8,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub fn failure(message: impl Into<String>) -> Error {
    Error {
        message: message.into(),
        code: 1,
    }
}

pub fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(failure(message))
}

pub fn cannot(action: &str, path: &Path, cause: impl fmt::Display) -> Error {
    let cause = cause.to_string();
    failure(format!(
        "cannot {action} {}: {}",
        path.display(),
        cause.trim_end()
    ))
}

pub fn warn(message: impl fmt::Display) {
    eprintln!("xtask: warning: {message}");
}

pub fn emit(text: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(|cause| match cause.kind() {
            ErrorKind::BrokenPipe => Error {
                message: String::new(),
                code: 1,
            },
            _ => failure(format!("cannot write to stdout: {cause}")),
        })
}

fn distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];

    for (i, a) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, b) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(a != b);
            current[j + 1] = (previous[j + 1] + 1).min(current[j] + 1).min(substitution);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

pub fn nearest<'a>(word: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    names
        .into_iter()
        .map(|name| (distance(word, name), name))
        .filter(|(gap, name)| *gap <= 2 && gap * 3 <= word.len().max(name.len()))
        .min_by_key(|(gap, _)| *gap)
        .map(|(_, name)| name)
}
