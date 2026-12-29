//! The authoring form as a JSON Schema, from the same tables the compiler
//! reads.

use super::{Form, Holds, COMPARISONS, OTHERWISE};
use serde_json::{json, Map, Value};

/// A schema that every document this form loads is valid against. The reverse
/// does not hold: a schema cannot say that a regex compiles or that names
/// differ, so loading is what decides.
pub(crate) fn schema(domain: &str, form: &Form) -> Value {
    let actions = || form.actions.iter().map(|a| (a.key, reference("text")));

    let mut document = object([
        ("domain", json!({"const": domain})),
        ("rules", list_of("rule")),
        (OTHERWISE, reference(OTHERWISE)),
    ]);
    let mut required = vec!["domain", "rules"];
    for header in form.header {
        document["properties"][header.key] = json!({"enum": header.values});
        required.push(header.key);
    }
    document["required"] = json!(required);
    document["$schema"] = json!("https://json-schema.org/draft/2020-12/schema");
    document["title"] = json!(format!("xuma rules for the {domain} domain"));

    // A name, a condition and one action.
    let name = json!({"type": "string", "minLength": 1, "not": {"const": OTHERWISE}});
    let mut rule = object([("name", name), ("when", reference("when"))]);
    if let Value::Object(properties) = &mut rule["properties"] {
        properties.extend(actions().map(|(k, v)| (k.to_owned(), v)));
    }
    rule["required"] = json!(["name", "when"]);
    rule["minProperties"] = json!(3);
    rule["maxProperties"] = json!(3);

    let mut otherwise = object(actions());
    otherwise["minProperties"] = json!(1);
    otherwise["maxProperties"] = json!(1);

    document["$defs"] = json!({
        "text": {"type": "string", "minLength": 1},
        "rule": rule,
        OTHERWISE: otherwise,
        "when": when(form, false),
        "whenUnderNot": when(form, true),
        "match": comparison(false, false),
        "matchUnderNot": comparison(false, true),
        "matchValue": comparison(true, false),
        "matchValueUnderNot": comparison(true, true),
    });
    document
}

fn when(form: &Form, negated: bool) -> Value {
    let suffix = if negated { "UnderNot" } else { "" };
    let when = format!("when{suffix}");
    let mut words = object([
        ("any", list_of(&when)),
        ("all", list_of(&when)),
        ("not", reference("whenUnderNot")),
    ]);
    for word in form.words {
        let names = |of: &str| {
            json!({
                "type": "object",
                "minProperties": 1,
                "additionalProperties": reference(&format!("{of}{suffix}")),
            })
        };
        words["properties"][word.word] = match word.holds {
            Holds::Text => reference(&format!("match{suffix}")),
            Holds::NamedText => names("match"),
            Holds::NamedValue => names("matchValue"),
            Holds::Cel => reference("text"),
        };
    }
    words["minProperties"] = json!(1);
    words
}

fn comparison(takes_bool: bool, negated: bool) -> Value {
    let one_or_any = json!({"anyOf": [reference("text"), list_of("text")]});
    let mut comparisons = COMPARISONS.to_vec();
    let mut full = object(comparisons.iter().map(|c| (*c, reference("text"))));
    full["properties"]["exact"] = one_or_any.clone();
    if takes_bool {
        comparisons.push("bool");
        full["properties"]["bool"] = json!({"type": "boolean"});
    }
    full["properties"]["ignoreCase"] = json!({"type": "boolean"});
    full["properties"]["required"] = json!({"type": "boolean"});
    let one: Vec<_> = comparisons
        .iter()
        .map(|c| json!({"required": [c]}))
        .collect();
    full["oneOf"] = json!(one);
    if negated {
        full["required"] = json!(["required"]);
        return full;
    }
    json!({"anyOf": [one_or_any, full]})
}

fn object<'a>(properties: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    let properties: Map<_, _> = properties
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    json!({"type": "object", "additionalProperties": false, "properties": properties})
}

fn list_of(definition: &str) -> Value {
    json!({"type": "array", "minItems": 1, "items": reference(definition)})
}

fn reference(definition: &str) -> Value {
    json!({"$ref": format!("#/$defs/{definition}")})
}
