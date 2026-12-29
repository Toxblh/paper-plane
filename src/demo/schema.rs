//! The TL schema as data: neutral values, return types and reply validation.
//!
//! The generated bindings `unwrap()` every response they deserialise, so a
//! fixture with a missing field or a mistyped constructor would abort the
//! application. Everything the demo sends is therefore checked against the
//! schema first and replaced by an error when it does not fit.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;
use serde_json::json;

struct Field {
    name: String,
    tl_type: String,
    /// The bindings make a field an `Option` on exactly these doc phrases.
    nullable: bool,
    nullable_items: bool,
}

#[derive(Default)]
struct Schema {
    fields: HashMap<String, Vec<Field>>,
    /// Class of each constructor.
    class_of: HashMap<String, String>,
    /// First constructor of each polymorphic class.
    first_of_class: HashMap<String, String>,
    /// Result class of each function.
    returns: HashMap<String, String>,
}

fn schema() -> &'static Schema {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    SCHEMA.get_or_init(|| parse(include_str!("../../vendor/tdlib-rs/tl/api.tl")))
}

fn parse(source: &str) -> Schema {
    let mut schema = Schema::default();
    let mut docs = String::new();
    let mut functions = false;
    for line in source.lines() {
        if line.starts_with("---functions---") {
            functions = true;
            continue;
        }
        if let Some(comment) = line.strip_prefix("//") {
            docs.push_str(comment.trim_start_matches('-'));
            docs.push(' ');
            continue;
        }
        let Some((left, class)) = line.trim_end_matches(';').split_once(" = ") else {
            docs.clear();
            continue;
        };
        let mut parts = left.split_whitespace();
        let Some(constructor) = parts.next() else {
            docs.clear();
            continue;
        };
        // The bindings leave out what only bots can use: whole definitions
        // and single fields. So must this mirror of them.
        const BOTS_ONLY: &str = "; for bots only";
        if param_doc(&docs, "description").contains(BOTS_ONLY) {
            docs.clear();
            continue;
        }
        if functions {
            schema.returns.insert(constructor.to_owned(), class.trim().to_owned());
            docs.clear();
            continue;
        }
        let fields = parts
            .filter_map(|part| part.split_once(':'))
            .filter(|(name, _)| !param_doc(&docs, name).contains(BOTS_ONLY))
            .map(|(name, tl_type)| {
                let doc = param_doc(&docs, name);
                Field {
                    name: name.to_owned(),
                    tl_type: tl_type.to_owned(),
                    nullable: doc.contains("; may be null") || doc.contains("; pass null"),
                    nullable_items: doc.contains("; messages may be null"),
                }
            })
            .collect();
        schema.fields.insert(constructor.to_owned(), fields);
        schema.class_of.insert(constructor.to_owned(), class.trim().to_owned());
        schema
            .first_of_class
            .entry(class.trim().to_owned())
            .or_insert_with(|| constructor.to_owned());
        docs.clear();
    }
    schema
}

/// The text of one `@name description` section of a doc comment.
fn param_doc<'a>(docs: &'a str, name: &str) -> &'a str {
    let marker = format!("@{name} ");
    let Some(start) = docs.find(&marker) else {
        return "";
    };
    let rest = &docs[start + marker.len()..];
    &rest[..rest.find(" @").unwrap_or(rest.len())]
}

/// The class a function answers with, e.g. `getMe` → `User`.
pub(super) fn return_class(function: &str) -> Option<&'static str> {
    schema().returns.get(function).map(String::as_str)
}

#[cfg(test)]
pub(super) fn function_names() -> impl Iterator<Item = &'static str> {
    schema().returns.keys().map(String::as_str)
}

/// The neutral value of a class: its first constructor with neutral fields.
pub(super) fn neutral_of_class(class: &str) -> Value {
    let constructor = schema()
        .first_of_class
        .get(class)
        .map(String::as_str)
        .unwrap_or(class);
    neutral_object(constructor, 0)
}

pub(super) fn neutral_object(constructor: &str, depth: usize) -> Value {
    let mut object = json!({ "@type": constructor });
    let Some(fields) = schema().fields.get(constructor) else {
        return object;
    };
    for field in fields {
        object[field.name.as_str()] = if field.nullable {
            Value::Null
        } else {
            neutral(&field.tl_type, depth + 1)
        };
    }
    object
}

fn neutral(tl_type: &str, depth: usize) -> Value {
    match tl_type {
        "int32" | "int53" => json!(0),
        "double" => json!(0.0),
        // 64-bit integers travel as strings in TDLib's JSON.
        "int64" => json!("0"),
        "string" | "bytes" => json!(""),
        "Bool" => json!(false),
        _ if tl_type.starts_with("vector<") => json!([]),
        // A schema cycle through non-nullable fields would never end.
        _ if depth > 16 => Value::Null,
        _ => {
            let constructor = schema()
                .first_of_class
                .get(tl_type)
                .map(String::as_str)
                .unwrap_or(tl_type);
            neutral_object(constructor, depth)
        }
    }
}

fn class_name(tl_type: &str) -> String {
    let mut name = tl_type.to_owned();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

/// Checks that `value` is what the bindings can deserialise as `class`
/// (a class name such as `Messages`, or a field type such as `vector<int53>`).
pub(super) fn validate(value: &Value, tl_type: &str) -> Result<(), String> {
    check(value, tl_type, false, false, "$")
}

fn check(value: &Value, tl_type: &str, nullable: bool, nullable_items: bool, path: &str) -> Result<(), String> {
    if value.is_null() {
        return if nullable {
            Ok(())
        } else {
            Err(format!("{path}: null where {tl_type} is required"))
        };
    }
    let fail = |what: &str| Err(format!("{path}: expected {what} ({tl_type}), got {value}"));
    match tl_type {
        "int32" | "int53" => match value.as_i64() {
            Some(_) => Ok(()),
            None => fail("an integer"),
        },
        "double" => match value.as_f64() {
            Some(_) => Ok(()),
            None => fail("a number"),
        },
        "int64" => match value.as_str().map(str::parse::<i64>) {
            Some(Ok(_)) => Ok(()),
            _ => fail("a 64-bit integer as a string"),
        },
        "string" | "bytes" => match value {
            Value::String(_) => Ok(()),
            _ => fail("a string"),
        },
        "Bool" => match value {
            Value::Bool(_) => Ok(()),
            _ => fail("a boolean"),
        },
        _ => {
            if let Some(inner) = tl_type.strip_prefix("vector<").and_then(|t| t.strip_suffix('>')) {
                let Some(items) = value.as_array() else {
                    return fail("an array");
                };
                return items
                    .iter()
                    .enumerate()
                    .try_for_each(|(i, item)| check(item, inner, nullable_items, false, &format!("{path}[{i}]")));
            }
            let schema = schema();
            // The bindings serialise a nested struct without its tag; only a
            // polymorphic class needs one to be told apart.
            let constructor = match value.get("@type").and_then(Value::as_str) {
                Some(constructor) => constructor,
                None if value.is_object() && schema.fields.contains_key(tl_type) => tl_type,
                None => return fail("an object with @type"),
            };
            let (Some(class), Some(fields)) = (schema.class_of.get(constructor), schema.fields.get(constructor))
            else {
                return Err(format!("{path}: unknown constructor {constructor}"));
            };
            if *class != class_name(tl_type) {
                return Err(format!("{path}: {constructor} is a {class}, not a {tl_type}"));
            }
            let object = value.as_object().expect("has @type, so it is an object");
            for key in object.keys() {
                if key != "@type" && key != "@extra" && !fields.iter().any(|f| f.name == *key) {
                    return Err(format!("{path}: {constructor} has no field {key}"));
                }
            }
            for field in fields {
                let Some(inner) = object.get(&field.name) else {
                    return Err(format!("{path}: {constructor} lacks {}", field.name));
                };
                check(
                    inner,
                    &field.tl_type,
                    field.nullable,
                    field.nullable_items,
                    &format!("{path}.{}", field.name),
                )?;
            }
            Ok(())
        }
    }
}

/// A `constructor` object: neutral fields overridden by `patch`.
pub(super) fn object(constructor: &str, patch: Value) -> Value {
    let mut object = neutral_object(constructor, 0);
    if let Value::Object(patch) = patch {
        for (key, value) in patch {
            object[key.as_str()] = value;
        }
    }
    object
}
