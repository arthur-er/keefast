//! Editing Codex's `config.toml` with toml_edit, which keeps the comments, key order and
//! formatting of everything Connect doesn't change.
//!
//! The server is a `[mcp_servers.keefast]` table, as Codex's docs write one; an existing one is
//! replaced where it stands, with the comments above it. Its shell's variables go in
//! `[shell_environment_policy]`'s `set` table. A table left empty by a removal is removed too,
//! so a Disconnect leaves the file as it was before the Connect.

use serde_json::{Map, Value};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike};

use super::json::Json;

/// The document `text` holds, or why it can't be read. A missing file is an empty document.
pub(super) fn parse(text: Option<&str>) -> Result<DocumentMut, String> {
    text.unwrap_or_default()
        .parse::<DocumentMut>()
        .map_err(|error| error.message().to_owned())
}

/// The table-like item at `key` in `table`, or why it isn't one.
fn table_like<'a>(
    table: &'a dyn TableLike,
    key: &str,
) -> Result<Option<&'a dyn TableLike>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(item) => item
            .as_table_like()
            .map(Some)
            .ok_or_else(|| format!("its {key} isn't a table")),
    }
}

/// The server `name` under `mcp_servers`, as a tool reading it gets it.
pub(super) fn server(document: &DocumentMut, name: &str) -> Result<Option<Value>, String> {
    let Some(servers) = table_like(document.as_table(), "mcp_servers")? else {
        return Ok(None);
    };
    Ok(servers.get(name).map(value_of))
}

/// The variable `name` its shell gets from `shell_environment_policy.set`.
pub(super) fn shell_variable(document: &DocumentMut, name: &str) -> Result<Option<String>, String> {
    let Some(policy) = table_like(document.as_table(), "shell_environment_policy")? else {
        return Ok(None);
    };
    let Some(set) = table_like(policy, "set")? else {
        return Ok(None);
    };
    Ok(set.get(name).and_then(Item::as_str).map(str::to_owned))
}

/// Whether `shell_environment_policy.include_only` keeps only some variables, which may drop
/// the ones Connect sets.
pub(super) fn shell_keeps_only_some(document: &DocumentMut) -> bool {
    document
        .get("shell_environment_policy")
        .and_then(|policy| policy.get("include_only"))
        .and_then(Item::as_array)
        .is_some_and(|patterns| !patterns.is_empty())
}

/// The server `name` under `mcp_servers` as it is written, to put back as it was.
pub(super) fn server_item(document: &DocumentMut, name: &str) -> Option<Item> {
    document
        .get("mcp_servers")
        .and_then(Item::as_table_like)
        .and_then(|servers| servers.get(name))
        .cloned()
}

/// Puts `item`, the server `name` as it was written, back under `mcp_servers`, where it stood
/// and with the comments it had; `None` removes the server.
pub(super) fn put_server_item(
    document: &mut DocumentMut,
    name: &str,
    item: Option<&Item>,
) -> Result<(), String> {
    let Some(item) = item else {
        return set_server(document, name, None);
    };
    let root = document.as_table_mut();
    let servers = root.entry("mcp_servers").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    match servers {
        Item::Table(servers) => {
            servers.insert(name, item.clone());
        }
        other => {
            let servers = other
                .as_table_like_mut()
                .ok_or_else(|| "its mcp_servers isn't a table".to_owned())?;
            let value = item
                .clone()
                .into_value()
                .map_err(|_| "its mcp_servers can't hold the server as it was".to_owned())?;
            servers.insert(name, Item::Value(value));
        }
    }
    Ok(())
}

/// Sets the server `name` to `server`, or removes it when `None`.
pub(super) fn set_server(
    document: &mut DocumentMut,
    name: &str,
    server: Option<&Json>,
) -> Result<(), String> {
    let root = document.as_table_mut();
    if root
        .get("mcp_servers")
        .is_some_and(|item| item.as_table_like().is_none())
    {
        return Err("its mcp_servers isn't a table".to_owned());
    }
    match server {
        Some(server) => {
            let servers = root.entry("mcp_servers").or_insert_with(|| {
                let mut table = Table::new();
                table.set_implicit(true);
                Item::Table(table)
            });
            match servers {
                Item::Table(servers) => {
                    let mut table = table_of(server);
                    // A replaced server keeps its place in the file and the comments above it.
                    if let Some(Item::Table(old)) = servers.get(name) {
                        table.set_position(old.position());
                        *table.decor_mut() = old.decor().clone();
                    }
                    servers.insert(name, Item::Table(table));
                }
                other => {
                    let servers = other.as_table_like_mut().expect("checked to be table-like");
                    servers.insert(name, Item::Value(inline_of(server).into()));
                }
            }
        }
        None => {
            let mut comments = None;
            if let Some(servers) = root
                .get_mut("mcp_servers")
                .and_then(Item::as_table_like_mut)
            {
                if let Some(Item::Table(old)) = servers.get(name) {
                    comments = old
                        .decor()
                        .prefix()
                        .and_then(|prefix| prefix.as_str())
                        .filter(|prefix| prefix.contains('#'))
                        .map(|prefix| (old.position(), prefix.to_owned()));
                }
                servers.remove(name);
                if servers.is_empty() {
                    root.remove("mcp_servers");
                }
            }
            // The comments above a removed table may be about the file, or what follows: they
            // go above the next table, or at the end.
            if let Some((position, comments)) = comments {
                keep_comments(document, position, &comments);
            }
        }
    }
    Ok(())
}

/// Puts `comments` above the first table after `position`, or at the end of the document.
fn keep_comments(document: &mut DocumentMut, position: Option<isize>, comments: &str) {
    fn next_after(
        table: &Table,
        position: isize,
        at: &mut Vec<String>,
        best: &mut Option<(isize, Vec<String>)>,
    ) {
        for (key, item) in table.iter() {
            let Item::Table(child) = item else { continue };
            at.push(key.to_owned());
            if let Some(child_position) = child.position()
                && child_position > position
                && !child.is_implicit()
                && best
                    .as_ref()
                    .is_none_or(|(found, _)| child_position < *found)
            {
                *best = Some((child_position, at.clone()));
            }
            next_after(child, position, at, best);
            at.pop();
        }
    }
    let mut best = None;
    if let Some(position) = position {
        next_after(document.as_table(), position, &mut Vec::new(), &mut best);
    }
    let Some((_, path)) = best else {
        let trailing = document.trailing().as_str().unwrap_or_default().to_owned();
        document.set_trailing(format!("{trailing}{comments}"));
        return;
    };
    let mut table = document.as_table_mut();
    for key in &path {
        table = table
            .get_mut(key)
            .and_then(Item::as_table_mut)
            .expect("found walking the same tables");
    }
    let prefix = table
        .decor()
        .prefix()
        .and_then(|prefix| prefix.as_str())
        .unwrap_or_default()
        .to_owned();
    table.decor_mut().set_prefix(format!("{comments}{prefix}"));
}

/// Sets each of `variables` in `shell_environment_policy.set`, or removes it when `None`.
pub(super) fn set_shell_variables(
    document: &mut DocumentMut,
    variables: &[(&str, Option<String>)],
) -> Result<(), String> {
    let root = document.as_table_mut();
    let policy_is_table = |root: &Table| {
        root.get("shell_environment_policy")
            .is_none_or(|item| item.as_table_like().is_some())
    };
    if !policy_is_table(root) {
        return Err("its shell_environment_policy isn't a table".to_owned());
    }
    let setting = variables.iter().any(|(_, value)| value.is_some());
    if !setting && root.get("shell_environment_policy").is_none() {
        return Ok(());
    }
    let policy = root
        .entry("shell_environment_policy")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .expect("checked to be table-like");
    if policy
        .get("set")
        .is_some_and(|item| item.as_table_like().is_none())
    {
        return Err("its shell_environment_policy.set isn't a table".to_owned());
    }
    if setting && policy.get("set").is_none() {
        policy.insert("set", Item::Value(InlineTable::new().into()));
    }
    if let Some(set) = policy.get_mut("set").and_then(Item::as_table_like_mut) {
        for (name, value) in variables {
            match value {
                Some(value) => {
                    set.insert(name, toml_edit::value(value.as_str()));
                }
                None => {
                    set.remove(name);
                }
            }
        }
        if set.is_empty() {
            policy.remove("set");
        }
    }
    if policy.is_empty() {
        root.remove("shell_environment_policy");
    }
    Ok(())
}

/// `server` as a `[mcp_servers.<name>]` table: its lists as arrays, its objects inline.
fn table_of(server: &Json) -> Table {
    let mut table = Table::new();
    if let Json::Obj(pairs) = server {
        for (key, value) in pairs {
            table.insert(key, Item::Value(value_for(value)));
        }
    }
    table
}

fn inline_of(server: &Json) -> InlineTable {
    let mut table = InlineTable::new();
    if let Json::Obj(pairs) = server {
        for (key, value) in pairs {
            table.insert(key, value_for(value));
        }
    }
    table
}

fn value_for(value: &Json) -> toml_edit::Value {
    match value {
        // TOML has no null: what a Codex config held before is put back as its own items, so
        // Connect never writes one.
        Json::Null => "".into(),
        Json::Bool(value) => (*value).into(),
        Json::Num(number) => number
            .parse::<i64>()
            .map(toml_edit::Value::from)
            .or_else(|_| number.parse::<f64>().map(toml_edit::Value::from))
            .unwrap_or_else(|_| number.as_str().into()),
        Json::Str(string) => string.as_str().into(),
        Json::List(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(value_for(item));
            }
            array.into()
        }
        Json::Obj(_) => inline_of(value).into(),
    }
}

/// An item as JSON, for comparing what was written with what was meant and finding a token.
/// Dates and other kinds Connect never writes read as `null`.
fn value_of(item: &Item) -> Value {
    match item {
        Item::Value(value) => json_of(value),
        Item::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_owned(), value_of(item)))
                .collect::<Map<_, _>>(),
        ),
        Item::ArrayOfTables(_) | Item::None => Value::Null,
    }
}

fn json_of(value: &toml_edit::Value) -> Value {
    match value {
        toml_edit::Value::String(string) => Value::String(string.value().clone()),
        toml_edit::Value::Boolean(boolean) => Value::Bool(*boolean.value()),
        toml_edit::Value::Integer(integer) => Value::from(*integer.value()),
        toml_edit::Value::Array(array) => Value::Array(array.iter().map(json_of).collect()),
        toml_edit::Value::InlineTable(table) => Value::Object(
            table
                .iter()
                .map(|(key, value)| (key.to_owned(), json_of(value)))
                .collect::<Map<_, _>>(),
        ),
        toml_edit::Value::Float(_) | toml_edit::Value::Datetime(_) => Value::Null,
    }
}
