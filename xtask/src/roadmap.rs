use std::path::Path;

use toml_edit::{InlineTable, Item, Value};

use crate::error::{Result, fail, warn};
use crate::manifest::{load, read_document, styled};

#[derive(Debug, Clone)]
pub struct RoadmapEntry {
    pub group: Option<String>,
    pub name: String,
}

pub fn roadmap_entries(root: &Path) -> Vec<RoadmapEntry> {
    let path = root.join(".project.toml");
    if !path.is_file() {
        return Vec::new();
    }
    let doc = match read_document(&path) {
        Ok(doc) => doc,
        Err(error) => {
            warn(format!("skipping the roadmap check\n  note: {error}"));
            return Vec::new();
        }
    };
    let Some(topics) = doc
        .get("taxonomy")
        .and_then(|taxonomy| taxonomy.get("topics"))
    else {
        return Vec::new();
    };
    if let Some(array) = topics.as_array() {
        return array
            .iter()
            .filter_map(Value::as_inline_table)
            .filter_map(|entry| {
                let name = entry.get("name").and_then(Value::as_str)?.to_owned();
                let group = entry
                    .get("group")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Some(RoadmapEntry { group, name })
            })
            .collect();
    }
    if let Some(tables) = topics.as_array_of_tables() {
        return tables
            .iter()
            .filter_map(|entry| {
                let name = entry.get("name").and_then(Item::as_str)?.to_owned();
                let group = entry.get("group").and_then(Item::as_str).map(str::to_owned);
                Some(RoadmapEntry { group, name })
            })
            .collect();
    }
    Vec::new()
}

pub fn topic_group<'a>(entries: &'a [RoadmapEntry], topic: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|entry| entry.name == topic)
        .and_then(|entry| entry.group.as_deref())
}

pub fn upsert_roadmap_topic(
    root: &Path,
    theme: &str,
    topic: &str,
    purpose: Option<&str>,
) -> Result<Option<Vec<u8>>> {
    let path = root.join(".project.toml");
    if !path.is_file() {
        return Ok(None);
    }
    let (mut doc, style) = load(&path)?;
    let Some(topics) = doc
        .get_mut("taxonomy")
        .and_then(|taxonomy| taxonomy.get_mut("topics"))
    else {
        return Ok(None);
    };
    let Some(array) = topics.as_array_mut() else {
        return Ok(None);
    };

    let mut last_in_group = None;
    for (idx, value) in array.iter().enumerate() {
        let Some(table) = value.as_inline_table() else {
            continue;
        };
        if let Some(name) = table.get("name").and_then(Value::as_str)
            && name == topic
        {
            if let Some(existing_group) = table.get("group").and_then(Value::as_str)
                && existing_group != theme
            {
                return fail(format!(
                    "topic '{topic}' is already in .project.toml under group '{existing_group}', not '{theme}'"
                ));
            }
            return Ok(None);
        }
        if table.get("group").and_then(Value::as_str) == Some(theme) {
            last_in_group = Some(idx);
        }
    }

    let mut entry = InlineTable::new();
    entry.insert("group", Value::from(theme));
    entry.insert("name", Value::from(topic));
    if let Some(purpose) = purpose {
        entry.insert("purpose", Value::from(purpose));
    }
    entry.fmt();

    let (insert_at, prefix) = match last_in_group {
        Some(idx) => (idx + 1, "\n  "),
        None if array.is_empty() => (0, "\n  "),
        None => (array.len(), "\n\n  "),
    };
    array.insert_formatted(insert_at, Value::InlineTable(entry));
    if let Some(value) = array.get_mut(insert_at) {
        let decor = value.decor_mut();
        decor.set_prefix(prefix);
        decor.set_suffix("");
    }
    Ok(Some(styled(&doc.to_string(), &style)))
}
