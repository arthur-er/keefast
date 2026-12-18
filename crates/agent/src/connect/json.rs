//! Editing a tool's JSON config, keeping every byte Connect doesn't change: other keys and
//! servers, their order, whitespace, and comments where the tool allows them.
//!
//! The text is parsed into jsonc-parser's concrete syntax tree, which keeps trivia, and only
//! the properties Connect sets or removes are touched. A property set where there was none is
//! appended to its object, indented as the object's other properties are.

use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use serde_json::{Map, Value};

/// What a tool's JSON may hold beyond plain JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    /// Plain JSON, as a tool that parses its file with `JSON.parse` reads it.
    Strict,
    /// JSON with `//` and `/* */` comments and trailing commas, as VS Code's settings are.
    Commented,
}

impl Dialect {
    fn options(self) -> ParseOptions {
        let lenient = self == Self::Commented;
        ParseOptions {
            allow_comments: lenient,
            allow_trailing_commas: lenient,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
            allow_bare_decimal_point_numbers: false,
            allow_non_finite_numbers: false,
            allow_extended_string_escapes: false,
        }
    }
}

/// A JSON value as Connect writes it: strings, lists and objects, with an object's keys in the
/// order given, so what it writes reads as the tool's own documentation shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Json {
    Str(String),
    List(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn str(value: impl Into<String>) -> Self {
        Self::Str(value.into())
    }

    pub fn obj<const N: usize>(pairs: [(&str, Json); N]) -> Self {
        Self::Obj(
            pairs
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    /// The same value, as a tool reading it gets it.
    pub fn to_value(&self) -> Value {
        match self {
            Self::Str(string) => Value::String(string.clone()),
            Self::List(items) => Value::Array(items.iter().map(Self::to_value).collect()),
            Self::Obj(pairs) => Value::Object(
                pairs
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_value()))
                    .collect(),
            ),
        }
    }

    fn input(&self) -> CstInputValue {
        match self {
            Self::Str(string) => CstInputValue::String(string.clone()),
            Self::List(items) => CstInputValue::Array(items.iter().map(Self::input).collect()),
            Self::Obj(pairs) => CstInputValue::Object(
                pairs
                    .iter()
                    .map(|(key, value)| (key.clone(), value.input()))
                    .collect(),
            ),
        }
    }

    /// Written as JSON is usually formatted: two spaces a level, short lists on one line.
    fn pretty(&self, indent: usize, out: &mut String) {
        let pad = |level: usize| "  ".repeat(level);
        match self {
            Self::Str(string) => {
                out.push_str(&serde_json::to_string(string).expect("a string is plain JSON"));
            }
            Self::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.pretty(indent, out);
                }
                out.push(']');
            }
            Self::Obj(pairs) if pairs.is_empty() => out.push_str("{}"),
            Self::Obj(pairs) => {
                out.push_str("{\n");
                for (i, (key, value)) in pairs.iter().enumerate() {
                    out.push_str(&pad(indent + 1));
                    out.push_str(&serde_json::to_string(key).expect("a key is plain JSON"));
                    out.push_str(": ");
                    value.pretty(indent + 1, out);
                    if i + 1 < pairs.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                out.push_str(&pad(indent));
                out.push('}');
            }
        }
    }
}

/// A change to one property: `value` set at `key` in the object at `at` (from the root), or the
/// property removed when `value` is `None`.
pub(super) struct Edit<'a> {
    pub at: &'a [&'a str],
    pub key: &'a str,
    pub value: Option<Json>,
}

/// `text` read as a document: an object, or an empty object for a missing or blank file.
/// The reason it can't be read otherwise.
pub(super) fn read(text: Option<&str>, dialect: Dialect) -> Result<Map<String, Value>, String> {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        return Ok(Map::new());
    };
    match jsonc_parser::parse_to_serde_value::<Value>(text, &dialect.options()) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("it isn't a JSON object".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

/// The value at `at` then `key` in `document`, if there is one.
pub(super) fn get<'a>(
    document: &'a Map<String, Value>,
    at: &[&str],
    key: &str,
) -> Option<&'a Value> {
    let mut object = document;
    for step in at {
        object = object.get(*step)?.as_object()?;
    }
    object.get(key)
}

/// `text` with `edits` made, or the reason they can't be. A missing or blank file becomes a
/// new document with just the edits, formatted as JSON usually is.
pub(super) fn edit(
    text: Option<&str>,
    dialect: Dialect,
    edits: &[Edit<'_>],
) -> Result<String, String> {
    let document = read(text, dialect)?;
    for edit in edits {
        let mut object = &document;
        for (depth, step) in edit.at.iter().enumerate() {
            match object.get(*step) {
                None => break,
                Some(Value::Object(inner)) => object = inner,
                Some(_) => {
                    return Err(format!(
                        "its {} isn't an object",
                        edit.at[..=depth].join(".")
                    ));
                }
            }
        }
    }
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        let mut fresh = Json::Obj(Vec::new());
        for edit in edits {
            if let Some(value) = &edit.value {
                let mut object = &mut fresh;
                for step in edit.at.iter().chain([&edit.key]) {
                    let Json::Obj(pairs) = object else {
                        unreachable!("only objects are made on the way")
                    };
                    let at = match pairs.iter().position(|(key, _)| key == step) {
                        Some(at) => at,
                        None => {
                            pairs.push(((*step).to_owned(), Json::Obj(Vec::new())));
                            pairs.len() - 1
                        }
                    };
                    object = &mut pairs[at].1;
                }
                *object = value.clone();
            }
        }
        let mut out = String::new();
        fresh.pretty(0, &mut out);
        out.push('\n');
        return Ok(out);
    };
    let root = CstRootNode::parse(text, &dialect.options()).map_err(|error| error.to_string())?;
    let top = root
        .object_value()
        .ok_or_else(|| "it isn't a JSON object".to_owned())?;
    for edit in edits {
        match &edit.value {
            Some(value) => {
                let object = object_at(&top, edit.at, true).expect("made when missing");
                match object.get(edit.key) {
                    Some(property) => property.set_value(value.input()),
                    None => {
                        object.append(edit.key, value.input());
                    }
                }
            }
            None => {
                if let Some(property) =
                    object_at(&top, edit.at, false).and_then(|object| object.get(edit.key))
                {
                    property.remove();
                }
            }
        }
    }
    Ok(root.to_string())
}

/// The object at `at` below `top`, made where missing if `make`.
fn object_at(top: &CstObject, at: &[&str], make: bool) -> Option<CstObject> {
    let mut object = top.clone();
    for step in at {
        object = match object.object_value(step) {
            Some(inner) => inner,
            None if make => object.object_value_or_set(step),
            None => return None,
        };
    }
    Some(object)
}
