use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, Item, RawString, Value};

use crate::error::{Result, cannot, fail, failure};

pub const CRATES_DIR: &str = "crates";
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const DEFAULT_INDENT: &str = "    ";

pub struct Style {
    bom: bool,
    crlf: bool,
    final_newline: bool,
}

pub fn load(path: &Path) -> Result<(DocumentMut, Style)> {
    let bytes = fs::read(path).map_err(|cause| cannot("read", path, cause))?;
    let bom = bytes.starts_with(&BOM);
    let body = if bom { &bytes[BOM.len()..] } else { &bytes[..] };
    let text = std::str::from_utf8(body).map_err(|cause| cannot("read", path, cause))?;
    let style = Style {
        bom,
        crlf: text.contains("\r\n") && !text.replace("\r\n", "").contains('\n'),
        final_newline: text.ends_with('\n'),
    };
    let doc = text
        .parse::<DocumentMut>()
        .map_err(|cause| cannot("parse", path, cause))?;
    Ok((doc, style))
}

pub fn read_document(path: &Path) -> Result<DocumentMut> {
    load(path).map(|(doc, _)| doc)
}

pub fn styled(text: &str, style: &Style) -> Vec<u8> {
    let mut out = text.to_string();
    if style.final_newline {
        if !out.ends_with('\n') {
            out.push('\n');
        }
    } else {
        while out.ends_with('\n') || out.ends_with('\r') {
            out.pop();
        }
    }
    if style.crlf {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    let mut bytes = Vec::with_capacity(out.len() + BOM.len());
    if style.bom {
        bytes.extend_from_slice(&BOM);
    }
    bytes.extend_from_slice(out.as_bytes());
    bytes
}

pub fn workspace_members(doc: &DocumentMut) -> Option<&Array> {
    doc.get("workspace")?.get("members")?.as_array()
}

fn is_workspace_root(doc: &DocumentMut) -> bool {
    doc.get("workspace")
        .and_then(Item::as_table_like)
        .is_some_and(|workspace| !workspace.is_empty())
}

pub fn find_root() -> Result<PathBuf> {
    let cwd = env::current_dir()
        .map_err(|cause| failure(format!("cannot read the working directory: {cause}")))?;
    let mut notes = Vec::new();
    for dir in cwd.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        match read_document(&manifest) {
            Ok(doc) if is_workspace_root(&doc) => return Ok(dir.to_path_buf()),
            Ok(doc) if doc.get("workspace").is_some() => notes.push(format!(
                "{} has an empty [workspace] table",
                manifest.display()
            )),
            Ok(_) => notes.push(format!("{} has no [workspace] table", manifest.display())),
            Err(error) => notes.push(error.message),
        }
    }
    let mut message = format!(
        "no workspace manifest above {}, run this inside the repository",
        cwd.display()
    );
    for note in notes {
        message.push_str("\n  note: ");
        message.push_str(&note);
    }
    fail(message)
}

pub fn as_member(entry: &str) -> &str {
    entry
        .trim_start_matches("./")
        .trim_end_matches('/')
        .trim_end_matches("/*")
}

pub fn member_path(topic: &str) -> String {
    format!("{CRATES_DIR}/{topic}")
}

pub fn member_names(doc: &DocumentMut, path: &Path) -> Result<Vec<String>> {
    let array = workspace_members(doc)
        .ok_or_else(|| failure(format!("{} has no workspace.members array", path.display())))?;
    array
        .iter()
        .map(|value| {
            value.as_str().map(str::to_owned).ok_or_else(|| {
                failure(format!(
                    "{} has a workspace.members entry that is not a string",
                    path.display()
                ))
            })
        })
        .collect()
}

fn prefix_text(value: &Value) -> &str {
    value
        .decor()
        .prefix()
        .and_then(RawString::as_str)
        .unwrap_or("")
}

fn suffix_text(value: &Value) -> &str {
    value
        .decor()
        .suffix()
        .and_then(RawString::as_str)
        .unwrap_or("")
}

fn indent_after_newline(text: &str) -> Option<&str> {
    text.rsplit_once('\n').map(|(_, indent)| indent)
}

fn array_is_multiline(array: &Array) -> bool {
    array
        .iter()
        .any(|value| prefix_text(value).contains('\n') || suffix_text(value).contains('\n'))
        || array.trailing().as_str().is_some_and(|s| s.contains('\n'))
}

fn section_label(prefix: &str) -> Option<&str> {
    let (_, after_newline) = prefix.split_once('\n')?;
    after_newline.lines().rev().find_map(|line| {
        let rest = line.trim().strip_prefix('#')?.trim();
        let valid = !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        valid.then_some(rest)
    })
}

fn detected_indent(array: &Array, index: usize) -> String {
    let previous = index.checked_sub(1).and_then(|i| array.get(i));
    previous
        .and_then(|value| indent_after_newline(prefix_text(value)))
        .or_else(|| {
            array
                .get(index)
                .and_then(|value| indent_after_newline(prefix_text(value)))
        })
        .or_else(|| {
            array
                .iter()
                .find_map(|value| indent_after_newline(prefix_text(value)))
        })
        .unwrap_or(DEFAULT_INDENT)
        .to_owned()
}

fn splice_line(array: &mut Array, index: usize, member: &str) {
    let previous = index.checked_sub(1).and_then(|i| array.get(i));
    let indent = detected_indent(array, index);
    let following = array
        .get(index)
        .map_or_else(|| array.trailing().as_str().unwrap_or(""), prefix_text);
    let between = format!("{}{following}", previous.map_or("", suffix_text));

    let split = between.find('\n').map(|at| between.split_at(at));
    let prefix = match split {
        Some((head, _)) if !head.trim().is_empty() => format!("{head}\n{indent}"),
        _ => format!("\n{indent}"),
    };
    if let Some((_, tail)) = split {
        let tail = tail.to_owned();
        if let Some(i) = index.checked_sub(1)
            && let Some(value) = array.get_mut(i)
        {
            value.decor_mut().set_suffix("");
        }
        match array.get_mut(index) {
            Some(next) => next.decor_mut().set_prefix(tail),
            None => array.set_trailing(tail),
        }
    }

    array.insert(index, member);
    if let Some(value) = array.get_mut(index) {
        let decor = value.decor_mut();
        decor.set_prefix(prefix);
        decor.set_suffix("");
    }
}

fn splice_in_theme_section(array: &mut Array, member: &str, theme: &str, explicit: bool) -> bool {
    let sections: Vec<(usize, String)> = array
        .iter()
        .enumerate()
        .filter_map(|(idx, value)| {
            section_label(prefix_text(value)).map(|label| (idx, label.to_owned()))
        })
        .collect();
    if sections.is_empty() {
        return false;
    }

    if let Some(pos) = sections.iter().position(|(_, label)| label == theme) {
        let start = sections[pos].0;
        let end = sections.get(pos + 1).map_or(array.len(), |(idx, _)| *idx);
        let insert_at = (start..end)
            .find(|&idx| {
                array
                    .get(idx)
                    .and_then(Value::as_str)
                    .is_some_and(|name| as_member(name) > member)
            })
            .unwrap_or(end);

        if insert_at == start {
            let indent = detected_indent(array, start);
            let existing_prefix = array
                .get(start)
                .map_or_else(String::new, |v| prefix_text(v).to_owned());
            array.insert(start, member);
            if let Some(new_val) = array.get_mut(start) {
                let decor = new_val.decor_mut();
                decor.set_prefix(existing_prefix);
                decor.set_suffix("");
            }
            if let Some(shifted) = array.get_mut(start + 1) {
                shifted.decor_mut().set_prefix(format!("\n{indent}"));
            }
        } else {
            splice_line(array, insert_at, member);
        }
        return true;
    }

    // If no explicit theme section matches, place into `# examples` when present.
    if !explicit && let Some(pos) = sections.iter().position(|(_, label)| label == "examples") {
        let start = sections[pos].0;
        let end = sections.get(pos + 1).map_or(array.len(), |(idx, _)| *idx);
        let insert_at = (start..end)
            .find(|&idx| {
                array
                    .get(idx)
                    .and_then(Value::as_str)
                    .is_some_and(|name| as_member(name) > member)
            })
            .unwrap_or(end);
        if insert_at == start {
            let indent = detected_indent(array, start);
            let existing_prefix = array
                .get(start)
                .map_or_else(String::new, |v| prefix_text(v).to_owned());
            array.insert(start, member);
            if let Some(new_val) = array.get_mut(start) {
                let decor = new_val.decor_mut();
                decor.set_prefix(existing_prefix);
                decor.set_suffix("");
            }
            if let Some(shifted) = array.get_mut(start + 1) {
                shifted.decor_mut().set_prefix(format!("\n{indent}"));
            }
        } else {
            splice_line(array, insert_at, member);
        }
        return true;
    }

    // Only create a new `# <theme>` section when the array is organized by
    // section headers from the start.
    if sections[0].0 != 0 {
        return false;
    }

    // Add a new `# <theme>` section before `# tooling` (or `"xtask"`), else at the end.
    let insert_at = sections
        .iter()
        .find(|(_, label)| label == "tooling")
        .map(|(idx, _)| *idx)
        .or_else(|| {
            array
                .iter()
                .position(|v| v.as_str().is_some_and(|name| as_member(name) == "xtask"))
        })
        .unwrap_or(array.len());

    let indent = detected_indent(array, insert_at);
    let prefix = if insert_at == 0 {
        format!("\n{indent}# {theme}\n{indent}")
    } else {
        format!("\n\n{indent}# {theme}\n{indent}")
    };

    array.insert(insert_at, member);
    if let Some(value) = array.get_mut(insert_at) {
        let decor = value.decor_mut();
        decor.set_prefix(prefix);
        decor.set_suffix("");
    }
    true
}

pub fn insert_member(
    doc: &mut DocumentMut,
    member: &str,
    theme: Option<&str>,
    explicit_theme: bool,
) -> Result<()> {
    let array = doc
        .get_mut("workspace")
        .and_then(|workspace| workspace.get_mut("members"))
        .and_then(Item::as_array_mut)
        .ok_or_else(|| failure("the root manifest has no workspace.members array"))?;

    if array_is_multiline(array) {
        if let Some(theme) = theme
            && splice_in_theme_section(array, member, theme, explicit_theme)
        {
            return Ok(());
        }
        let index = array
            .iter()
            .position(|value| value.as_str().is_some_and(|name| as_member(name) > member))
            .unwrap_or(array.len());
        splice_line(array, index, member);
    } else {
        let index = array
            .iter()
            .position(|value| value.as_str().is_some_and(|name| as_member(name) > member))
            .unwrap_or(array.len());
        array.insert(index, member);
        if let Some(value) = array.get_mut(index) {
            let decor = value.decor_mut();
            decor.set_prefix(if index == 0 { "" } else { " " });
            decor.set_suffix("");
        }
        if index == 0
            && let Some(value) = array.get_mut(1)
        {
            value.decor_mut().set_prefix(" ");
        }
    }
    Ok(())
}
