//! The authoring form (D-081): a short config that compiles to the xDS form.
//!
//! ```yaml
//! domain: http
//! rules:
//!   - name: no-guest-delete
//!     when:
//!       method: DELETE
//!       header: { x-role: guest }
//!     action: refuse
//! ```
//!
//! A domain supplies its words as a [`Form`]; the grammar is the same for
//! every domain and lives here. These types are how a domain in this
//! repository plugs in, and are not part of what 0.1.0 promises (D-074).

mod schema;
pub(crate) use schema::schema;

use crate::domain::LoadError;
use serde_json::{json, Map, Value};

/// A domain's words in the authoring form.
#[derive(Debug, Clone, Copy)]
pub struct Form {
    /// The keys beside `domain` that every rule and `otherwise` sit under.
    pub header: &'static [Header],
    /// What `when` may read.
    pub words: &'static [Word],
    /// The keys that give a rule its action.
    pub actions: &'static [ActionKey],
}

/// A key the document must give once, such as `host`.
#[derive(Debug, Clone, Copy)]
pub struct Header {
    /// The key.
    pub key: &'static str,
    /// What it may be.
    pub values: &'static [&'static str],
    /// The typed config of the input it is compared with.
    pub input: fn() -> Value,
}

/// A word of `when`.
#[derive(Debug, Clone, Copy)]
pub struct Word {
    /// The word.
    pub word: &'static str,
    /// What is written under it.
    pub holds: Holds,
    /// The typed config of the input that makes this read, or why the read
    /// could never match.
    pub input: fn(&Read<'_>) -> Result<Value, String>,
}

/// What is written under a [`Word`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// One match, on text: `method: GET`.
    Text,
    /// Names the domain does not own, each with a match on text:
    /// `header: { x-role: admin }`.
    NamedText,
    /// As [`NamedText`](Self::NamedText), where a match may also be
    /// `{ bool: true }`.
    NamedValue,
    /// A CEL expression.
    Cel,
}

/// One read a rule makes.
#[derive(Debug, Clone, Copy)]
pub struct Read<'a> {
    /// The document's header values, in the order of [`Form::header`].
    pub header: &'a [&'a str],
    /// The name under the word, or empty for a word that holds no names.
    pub name: &'a str,
    /// `"string"` or `"bool"`.
    pub value_type: &'a str,
    /// Whether an absent value leaves the match undecided (D-069).
    pub required: bool,
    /// How the text is compared: `exact`, `prefix`, `suffix`, `contains` or
    /// `regex`. Empty when it is not text.
    pub comparison: &'a str,
    /// The texts it is compared with.
    pub texts: &'a [String],
    /// Whether the comparison ignores case.
    pub ignore_case: bool,
}

/// A key that gives a rule its action.
#[derive(Debug, Clone, Copy)]
pub struct ActionKey {
    /// The key.
    pub key: &'static str,
    /// The action's typed config, from the text the rule gives.
    pub action: fn(&str) -> Value,
}

const COMPARISONS: [&str; 5] = ["exact", "prefix", "suffix", "contains", "regex"];
const OTHERWISE: &str = "otherwise";

/// The type prefix and `name`, as a typed config's `@type`.
#[must_use]
pub fn type_url(name: &str) -> String {
    format!("type.googleapis.com/{name}")
}

/// Whether the document means to be an authoring form. An xDS `Matcher` has
/// neither key.
pub(crate) fn is_form(document: &Value) -> bool {
    document.get("domain").is_some() || document.get("rules").is_some()
}

type Result<T, E = LoadError> = std::result::Result<T, E>;

pub(crate) fn compile(domain: &str, form: Option<&Form>, document: &Value) -> Result<Value> {
    let document = mapping(document, "document")?;
    match document.get("domain").map(|d| text(d, "domain")) {
        None => {
            return Err(LoadError::at(
                "domain",
                "say which domain the rules are for",
            ))
        }
        Some(named) => {
            let named = named?;
            if named != domain {
                return Err(LoadError::at(
                    "domain",
                    &format!("the rules are for \"{named}\", and \"{domain}\" is loading them"),
                ));
            }
        }
    }
    let Some(form) = form else {
        return Err(LoadError::at(
            "domain",
            &format!("\"{domain}\" has no authoring form; write an xDS matcher"),
        ));
    };
    let known = |k: &str| {
        ["domain", "rules", OTHERWISE].contains(&k) || form.header.iter().any(|h| h.key == k)
    };
    if let Some(key) = document.keys().find(|k| !known(k)) {
        return Err(unknown("document", key));
    }

    let mut header = Vec::new();
    for h in form.header {
        match document.get(h.key).and_then(Value::as_str) {
            Some(value) if h.values.contains(&value) => header.push(value),
            _ => return Err(LoadError::at(h.key, &format!("needs {}", one_of(h.values)))),
        }
    }

    let compiler = Compiler {
        form,
        header: &header,
    };
    let mut names = vec![OTHERWISE];
    let mut matchers = Vec::new();
    let rules = document.get("rules").unwrap_or(&Value::Null);
    for (i, rule) in list(rules, "rules")?.iter().enumerate() {
        let at = format!("rules[{i}]");
        let mut rest = mapping(rule, &at)?.clone();
        let name = rule.get("name").unwrap_or(&Value::Null);
        text(name, &format!("{at}.name"))?;
        let name = name.as_str().unwrap_or_default();
        if names.contains(&name) {
            return Err(LoadError::at(
                &format!("{at}.name"),
                &format!("\"{name}\" is taken; a rule's name says which rule answered"),
            ));
        }
        names.push(name);
        rest.remove("name");
        let when = rest.remove("when").unwrap_or_default();
        matchers.push(json!({
            "predicate": compiler.when(&when, false, &format!("{at}.when"))?.predicate,
            "onMatch": compiler.action(&rest, name, &at)?,
        }));
    }

    let mut matcher = json!({"matcherList": {"matchers": matchers}});
    if let Some(action) = document.get(OTHERWISE) {
        let action = mapping(action, OTHERWISE)?;
        matcher["onNoMatch"] = compiler.action(action, OTHERWISE, OTHERWISE)?;
    }
    for (h, value) in form.header.iter().zip(&header).rev() {
        matcher = json!({"matcherTree": {
            "input": {"name": h.key, "typedConfig": (h.input)()},
            "exactMatchMap": {"map": {*value: {"matcher": matcher}}},
        }});
    }
    Ok(matcher)
}

/// A predicate, and how it can fail to decide. `and` stops at the first child
/// that is not a match, so children go in this order: a rule about one tool
/// then says "no match" for another before it asks for that tool's arguments.
struct Ranked {
    rank: Rank,
    predicate: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Decides,
    Requires,
    Expression,
}

struct Compiler<'a> {
    form: &'a Form,
    header: &'a [&'a str],
}

impl Compiler<'_> {
    fn action(&self, keys: &Map<String, Value>, name: &str, at: &str) -> Result<Value> {
        let actions: Vec<_> = self.form.actions.iter().map(|a| a.key).collect();
        if let Some(key) = keys.keys().find(|k| !actions.contains(&k.as_str())) {
            return Err(unknown(at, key));
        }
        let mut given = self
            .form
            .actions
            .iter()
            .filter(|a| keys.contains_key(a.key));
        let (Some(action), None) = (given.next(), given.next()) else {
            return Err(LoadError::at(
                at,
                &format!("needs one action: {}", one_of(&actions)),
            ));
        };
        let value = text(&keys[action.key], &format!("{at}.{}", action.key))?;
        Ok(json!({"action": {"name": name, "typedConfig": (action.action)(value)}}))
    }

    /// `negated` is whether this is under a `not`, at any depth.
    fn when(&self, when: &Value, negated: bool, at: &str) -> Result<Ranked> {
        let mut children = Vec::new();
        for (key, value) in sorted(mapping(when, at)?) {
            let at = format!("{at}.{key}");
            match key.as_str() {
                "any" | "all" => {
                    let items = list(value, &at)?.iter().enumerate();
                    let items = items
                        .map(|(i, item)| self.when(item, negated, &format!("{at}[{i}]")))
                        .collect::<Result<Vec<_>>>()?;
                    let op = if key == "any" {
                        "orMatcher"
                    } else {
                        "andMatcher"
                    };
                    children.push(join(op, items));
                }
                "not" => {
                    let inner = self.when(value, true, &at)?;
                    children.push(Ranked {
                        rank: inner.rank,
                        predicate: json!({"notMatcher": inner.predicate}),
                    });
                }
                _ => {
                    let word = self.form.words.iter().find(|w| w.word == key);
                    let word = word.ok_or_else(|| {
                        let words = self.form.words.iter().map(|w| w.word);
                        let words: Vec<_> = words.chain(["any", "all", "not"]).collect();
                        LoadError::at(&at, &format!("not a word of 'when', {}", one_of(&words)))
                    })?;
                    match word.holds {
                        Holds::Cel => children.push(self.cel(word, value, &at)?),
                        Holds::Text => children.push(self.read(word, "", value, negated, &at)?),
                        Holds::NamedText | Holds::NamedValue => {
                            for (name, value) in sorted(mapping(value, &at)?) {
                                let at = format!("{at}.{name}");
                                children.push(self.read(word, name, value, negated, &at)?);
                            }
                        }
                    }
                }
            }
        }
        Ok(join("andMatcher", children))
    }

    fn cel(&self, word: &Word, value: &Value, at: &str) -> Result<Ranked> {
        let expression = text(value, at)?;
        let read = Read {
            header: self.header,
            name: "",
            value_type: "cel",
            required: false,
            comparison: "",
            texts: &[],
            ignore_case: false,
        };
        let input = (word.input)(&read).map_err(|why| LoadError::at(at, &why))?;
        let matcher = json!({"customMatch": {"name": "cel", "typedConfig": {
            "@type": type_url("xds.type.matcher.v3.CelMatcher"),
            "exprMatch": {"celExprString": expression},
        }}});
        Ok(Ranked {
            rank: Rank::Expression,
            predicate: single(word.word, input, matcher),
        })
    }

    fn read(
        &self,
        word: &Word,
        name: &str,
        value: &Value,
        negated: bool,
        at: &str,
    ) -> Result<Ranked> {
        let shorthand;
        let fields = if let Value::Object(fields) = value {
            fields
        } else {
            shorthand = Map::from_iter([("exact".to_owned(), value.clone())]);
            &shorthand
        };
        let flag = |key: &str| match fields.get(key) {
            None => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(_) => Err(LoadError::at(&format!("{at}.{key}"), "true or false")),
        };
        let required = flag("required")?;
        if negated && required.is_none() {
            return Err(LoadError::at(
                at,
                "under 'not', an absent value would make the rule match; add 'required: true' \
                 to refuse to decide without it, or 'required: false' if that is meant",
            ));
        }
        let required = required.unwrap_or(false);
        let ignore_case = flag("ignoreCase")?;

        let mut rest = fields
            .iter()
            .filter(|(k, _)| !["required", "ignoreCase"].contains(&k.as_str()));
        let (Some((comparison, against)), None) = (rest.next(), rest.next()) else {
            return Err(LoadError::at(
                at,
                &format!("needs one comparison: {}", one_of(&COMPARISONS)),
            ));
        };

        let is_bool = comparison == "bool" && word.holds == Holds::NamedValue;
        let mut texts = Vec::new();
        let matcher = if is_bool {
            let (Value::Bool(expected), None) = (against, ignore_case) else {
                return Err(LoadError::at(
                    at,
                    "'bool' is true or false, and takes no case",
                ));
            };
            json!({"customMatch": {"name": "bool", "typedConfig": {
                "@type": type_url("xuma.core.v1.BoolMatcher"), "expected": expected,
            }}})
        } else if COMPARISONS.contains(&comparison.as_str()) {
            let alternatives = match against {
                Value::Array(_) if comparison == "exact" => list(against, at)?,
                one => std::slice::from_ref(one),
            };
            for t in alternatives {
                let t = text(t, at)?;
                // What a YAML block scalar adds. A lone newline is a real test
                // for a command of several lines.
                if t.ends_with('\n') && !t.trim().is_empty() {
                    return Err(LoadError::at(at, "ends in a newline; write it on one line"));
                }
                texts.push(t.to_owned());
            }
            string_matcher(comparison, &texts, ignore_case.unwrap_or(false))
        } else {
            return Err(LoadError::at(
                at,
                &format!(
                    "\"{comparison}\" is not a comparison, {}",
                    one_of(&COMPARISONS)
                ),
            ));
        };

        let input = (word.input)(&Read {
            header: self.header,
            name,
            value_type: if is_bool { "bool" } else { "string" },
            required,
            comparison: if is_bool { "" } else { comparison },
            texts: &texts,
            ignore_case: ignore_case.unwrap_or(false),
        })
        .map_err(|why| LoadError::at(at, &why))?;
        let label = if name.is_empty() { word.word } else { name };
        Ok(Ranked {
            rank: if required {
                Rank::Requires
            } else {
                Rank::Decides
            },
            predicate: single(label, input, matcher),
        })
    }
}

fn string_matcher(comparison: &str, texts: &[String], ignore_case: bool) -> Value {
    let one = |text: &String| {
        let mut matcher = if comparison == "regex" {
            json!({"safeRegex": {"regex": text}})
        } else {
            json!({comparison: text})
        };
        if ignore_case {
            matcher["ignoreCase"] = json!(true);
        }
        matcher
    };
    if let [text] = texts {
        return json!({"valueMatch": one(text)});
    }
    json!({"customMatch": {"name": "any", "typedConfig": {
        "@type": type_url("xds.type.matcher.v3.ListStringMatcher"),
        "patterns": texts.iter().map(one).collect::<Vec<_>>(),
    }}})
}

fn single(label: &str, input: Value, matcher: Value) -> Value {
    let mut predicate = json!({"input": {"name": label, "typedConfig": input}});
    if let (Value::Object(predicate), Value::Object(matcher)) = (&mut predicate, matcher) {
        predicate.extend(matcher);
    }
    json!({"singlePredicate": predicate})
}

/// xDS wants two children or more, so one stands for itself.
fn join(op: &str, mut children: Vec<Ranked>) -> Ranked {
    if children.len() == 1 {
        return children.remove(0);
    }
    children.sort_by_key(|c| c.rank);
    let rank = children.last().map_or(Rank::Decides, |c| c.rank);
    let children: Vec<_> = children.into_iter().map(|c| c.predicate).collect();
    Ranked {
        rank,
        predicate: json!({op: {"predicate": children}}),
    }
}

/// By key, whatever order the reader kept.
fn sorted(fields: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut fields: Vec<_> = fields.iter().collect();
    fields.sort_by_key(|(key, _)| *key);
    fields
}

fn mapping<'a>(value: &'a Value, at: &str) -> Result<&'a Map<String, Value>> {
    let map = value.as_object().filter(|m| !m.is_empty());
    map.ok_or_else(|| LoadError::at(at, "needs a mapping with something in it"))
}

fn list<'a>(value: &'a Value, at: &str) -> Result<&'a [Value]> {
    let list = value.as_array().filter(|l| !l.is_empty());
    list.map(Vec::as_slice)
        .ok_or_else(|| LoadError::at(at, "needs a list with something in it"))
}

fn text<'a>(value: &'a Value, at: &str) -> Result<&'a str> {
    let why = match value.as_str() {
        None => {
            format!("needs text, not {value}; quote it, or write {{ bool: ... }} for a boolean")
        }
        Some("") => "needs text, and this is empty".to_owned(),
        // "\b" in a YAML double-quoted string is a backspace, not a regex's
        // word boundary.
        Some(t) if t.chars().any(|c| c.is_control() && !"\t\n\r".contains(c)) => {
            "has a control character; write a regex in single quotes".to_owned()
        }
        Some(t) => return Ok(t),
    };
    Err(LoadError::at(at, &why))
}

fn unknown(at: &str, key: &str) -> LoadError {
    LoadError::at(at, &format!("unknown key \"{key}\""))
}

fn one_of(values: &[&str]) -> String {
    format!("one of {}", values.join(", "))
}
