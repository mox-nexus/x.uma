//! The domain's words in the authoring form (D-081).

use rumi_config::form::{type_url, ActionKey, Form, Holds, Read, Word};
use serde_json::{json, Value};

pub(crate) const FORM: Form = Form {
    header: &[],
    words: &[
        Word {
            word: "method",
            holds: Holds::Text,
            input: method,
        },
        Word {
            word: "path",
            holds: Holds::Text,
            input: path,
        },
        Word {
            word: "header",
            holds: Holds::NamedText,
            input: header,
        },
        Word {
            word: "query",
            holds: Holds::NamedText,
            input: |read| Ok(input("QueryParamInput", read)),
        },
        Word {
            word: "authority",
            holds: Holds::Text,
            input: |read| Ok(input("AuthorityInput", read)),
        },
        Word {
            word: "scheme",
            holds: Holds::Text,
            input: |read| Ok(input("SchemeInput", read)),
        },
    ],
    actions: &[ActionKey {
        key: "action",
        action: |name| json!({"@type": type_url("xuma.core.v1.NamedAction"), "name": name}),
    }],
};

fn input(message: &str, read: &Read<'_>) -> Value {
    let mut input = json!({
        "@type": type_url(&format!("xuma.http.v1.{message}")),
        "required": read.required,
    });
    if !read.name.is_empty() {
        input["name"] = json!(read.name);
    }
    input
}

fn method(read: &Read<'_>) -> Result<Value, String> {
    let lower = |t: &String| t.contains(|c: char| c.is_ascii_lowercase());
    if read.comparison != "regex" && !read.ignore_case && read.texts.iter().any(lower) {
        return Err("methods are compared with their case, and are upper case".into());
    }
    Ok(input("MethodInput", read))
}

fn path(read: &Read<'_>) -> Result<Value, String> {
    if read.comparison != "regex" && read.texts.iter().any(|t| t.contains(['?', '#'])) {
        return Err("the path has no query or fragment; match a query with 'query'".into());
    }
    if ["exact", "prefix"].contains(&read.comparison)
        && read.texts.iter().any(|t| !t.starts_with('/'))
    {
        return Err("a path starts with '/'".into());
    }
    Ok(input("PathInput", read))
}

fn header(read: &Read<'_>) -> Result<Value, String> {
    if read.name.starts_with(':') || read.name.eq_ignore_ascii_case("host") {
        return Err("use 'method', 'path', 'authority' or 'scheme'".into());
    }
    // RFC 9110's token characters.
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if !read.name.chars().all(token) {
        return Err("not a header name".into());
    }
    if read.name.contains(|c: char| c.is_ascii_uppercase()) {
        return Err("write header names in lower case; they match in any case".into());
    }
    Ok(input("HeaderInput", read))
}
