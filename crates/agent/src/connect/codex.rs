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
            if let Some(servers) = root
                .get_mut("mcp_servers")
                .and_then(Item::as_table_like_mut)
            {
                servers.remove(name);
                if servers.is_empty() {
                    root.remove("mcp_servers");
                }
            }
        }
    }
    Ok(())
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
