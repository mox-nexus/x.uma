//! The domain's words in the authoring form (D-081).

use crate::{antigravity, claude_code, CEL_INPUT, DECISION, FIELD_INPUT, PORTABLE_EVENTS};
use rumi_config::form::{type_url, ActionKey, Form, Header, Holds, Read, Word};
use serde_json::{json, Value};

pub(crate) const FORM: Form = Form {
    header: &[
        Header {
            key: "host",
            values: &[claude_code::NAME, antigravity::NAME],
            input: || field(&["host"]),
        },
        Header {
            key: "event",
            values: PORTABLE_EVENTS,
            input: || field(&["event"]),
        },
    ],
    words: &[
        Word {
            word: "payload",
            holds: Holds::NamedValue,
            input: payload,
        },
        Word {
            word: "cel",
            holds: Holds::Cel,
            input: |_| Ok(json!({"@type": type_url(CEL_INPUT)})),
        },
    ],
    actions: &[
        ActionKey {
            key: "allow",
            action: |reason| decision("VERDICT_ALLOW", reason),
        },
        ActionKey {
            key: "deny",
            action: |reason| decision("VERDICT_DENY", reason),
        },
        ActionKey {
            key: "ask",
            action: |reason| decision("VERDICT_ASK", reason),
        },
    ],
};

/// Payload fields that hold other fields. A read of one is always absent.
const OBJECTS: &[(&str, &str)] = &[
    (claude_code::NAME, "tool_input"),
    (antigravity::NAME, "toolCall"),
    (antigravity::NAME, "toolCall.args"),
];

fn payload(read: &Read<'_>) -> Result<Value, String> {
    let host = read.header[0];
    let segments: Vec<_> = read.name.split('.').collect();
    let plain = |s: &&str| {
        s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    if !segments.iter().all(plain) {
        return Err(
            "a payload field is names joined by dots, as in tool_input.command; to read the \
             items of a list, use 'cel'"
                .into(),
        );
    }
    if ["payload", claude_code::NAME, antigravity::NAME].contains(&segments[0]) {
        return Err("start at the agent host's own field, as in tool_input.command".into());
    }
    if OBJECTS.contains(&(host, read.name)) {
        return Err(format!(
            "\"{0}\" holds fields; name one, as in {0}.<field>",
            read.name
        ));
    }
    let mut path = vec!["payload", host];
    path.extend(segments);
    let mut input = field(&path);
    input["type"] = json!(read.value_type);
    input["required"] = json!(read.required);
    Ok(input)
}

fn field(path: &[&str]) -> Value {
    json!({"@type": type_url(FIELD_INPUT), "path": path})
}

fn decision(verdict: &str, reason: &str) -> Value {
    json!({"@type": type_url(DECISION), "verdict": verdict, "reason": reason})
}
