//! `xuma`: run a rule set against JSON, and answer an agent host's hook with
//! one (D-075 item 8, D-076).
//!
//! Holds a list of [`Domain`]s and no domain code: a new domain is a line in
//! [`domains`], and a new agent host is none.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

use serde_json::Value;
use xuma_config::domain::{find, Domain, DomainMatcher, TraceStep};
use xuma_config::protojson::{check_document_size, UniqueKeys};

mod hook;

const USAGE: &str = "\
Usage: xuma <command> [options]

Commands:
  match <config>               Match the JSON context on stdin; print the result
  hook <agent-host> <config>   Answer the agent host's hook payload on stdin
  check <config>               Say whether a config loads, and what it reads
  info [domain]                List the types a config may name
  schema <domain>              Print a JSON Schema for the domain's short form
  skill                        Print how to write a config, for a coding agent
  help                         Print this

Options:
  --domain <name>   For match and check: the domain, if the config does not say
  --trace           For match and hook: what each rule did, on stderr
  --version         Print the version

A config is an xDS Matcher or the short form, in YAML or JSON.

match exits 0 if the result is an action, 1 if it is not, and 2 if it could
not evaluate. hook exits as the agent host's contract says.
";

/// Every domain this command holds.
fn domains() -> [Domain; 3] {
    [
        xuma_config::kv::domain(),
        xuma_http::domain(),
        xuma_agent::domain(),
    ]
}

fn main() -> ExitCode {
    // `args` would panic on an argument that is not UTF-8.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (verb, rest) = match args.split_first() {
        Some((verb, rest)) => (verb.to_string_lossy(), rest),
        None => ("".into(), &[][..]),
    };
    let done = match &*verb {
        "hook" => return hook::run(rest),
        "match" => run_match(rest),
        "check" => check(rest),
        "info" => info(rest),
        "schema" => schema(rest),
        "skill" => print(include_str!("skill.md")),
        "help" | "--help" | "-h" => print(USAGE),
        "--version" | "-V" => print(concat!("xuma ", env!("CARGO_PKG_VERSION"), "\n")),
        "" => Err(format!("a command is required\n\n{USAGE}")),
        other => Err(format!("unknown command \"{other}\"\n\n{USAGE}")),
    };
    done.unwrap_or_else(|message| {
        tell(&format!("error: {message}"));
        ExitCode::from(2)
    })
}

/// What follows a verb.
#[derive(Default)]
struct Args {
    positional: Vec<OsString>,
    domain: Option<String>,
    trace: bool,
}

impl Args {
    /// `flags` are the ones the verb takes; any other is an error.
    fn parse(args: &[OsString], flags: &[&str]) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some(flag) if flag.starts_with('-') && !flags.contains(&flag) => {
                    return Err(format!("this command does not take \"{flag}\""));
                }
                Some("--trace") => parsed.trace = true,
                Some("--domain") => {
                    let name = args.next().and_then(|v| v.to_str());
                    parsed.domain = Some(name.ok_or("--domain needs a name")?.to_owned());
                }
                _ => parsed.positional.push(arg.clone()),
            }
        }
        Ok(parsed)
    }

    fn config(&self) -> Result<&OsStr, String> {
        match self.positional.as_slice() {
            [config] => Ok(config),
            [] => Err("a config file is required".into()),
            _ => Err("only one config file can be given".into()),
        }
    }
}

fn run_match(args: &[OsString]) -> Result<ExitCode, String> {
    let args = Args::parse(args, &["--domain", "--trace"])?;
    let document = read_config(args.config()?)?;
    let domains = domains();
    let rules = load(
        domain_of(&document, args.domain.as_deref(), &domains)?,
        &document,
    )?;

    let mut context = String::new();
    std::io::stdin()
        .read_to_string(&mut context)
        .map_err(|e| format!("could not read the context from stdin: {e}"))?;
    let context = serde_json::from_str(&context)
        .map_err(|e| format!("CONTEXT_INVALID: stdin is not JSON: {e}"))?;

    let trace = rules
        .trace(context)
        .map_err(|e| format!("{}: {e}", e.reason()))?;
    if args.trace {
        tell_steps(&trace.steps);
    }
    print(&format!("{}\n", trace.result.to_json()))?;
    Ok(ExitCode::from(u8::from(trace.result.action().is_none())))
}

fn check(args: &[OsString]) -> Result<ExitCode, String> {
    let args = Args::parse(args, &["--domain"])?;
    let document = read_config(args.config()?)?;
    let domains = domains();
    let domain = domain_of(&document, args.domain.as_deref(), &domains)?;
    let rules = load(domain, &document)?;

    let fallback = ["onNoMatch", "on_no_match", "otherwise"]
        .iter()
        .any(|key| document.get(key).is_some());
    let document = domain.to_xds(document).map_err(|e| e.to_string())?;
    let mut inputs = types(&document);
    inputs.retain(|name| domain.inputs().contains(name));
    let inputs: Vec<_> = inputs.into_iter().collect();
    print(&format!(
        "valid\n  domain:    {}\n  inputs:    {}\n  actions:   {}\n  fallback:  {}\n",
        domain.name(),
        if inputs.is_empty() {
            "none, so every context gets the same result".to_owned()
        } else {
            inputs.join(", ")
        },
        rules.actions().len(),
        if fallback {
            "yes"
        } else {
            "none, so a context that matches no rule gets no action"
        },
    ))
}

fn info(args: &[OsString]) -> Result<ExitCode, String> {
    let args = Args::parse(args, &[])?;
    let domains = domains();
    let shown = match args.positional.as_slice() {
        [] => &domains[..],
        [name] => {
            let domain = find(&domains, &name.to_string_lossy()).map_err(|e| e.to_string())?;
            std::slice::from_ref(domain)
        }
        _ => return Err("info takes one domain".into()),
    };
    let mut out = String::new();
    for domain in shown {
        let hosts: Vec<_> = domain.hosts().iter().map(|h| h.name().to_owned()).collect();
        out += &format!("{}\n", domain.name());
        for (label, names) in [
            ("inputs", domain.inputs()),
            ("matchers", domain.matchers()),
            ("tree matchers", domain.trees()),
            ("actions", domain.actions()),
            ("agent hosts", &hosts),
        ] {
            if !names.is_empty() {
                out += &format!("  {label}:\n    {}\n", names.join("\n    "));
            }
        }
    }
    print(&out)
}

fn schema(args: &[OsString]) -> Result<ExitCode, String> {
    let args = Args::parse(args, &[])?;
    let [name] = args.positional.as_slice() else {
        return Err("schema takes one domain".into());
    };
    let domains = domains();
    let domain = find(&domains, &name.to_string_lossy()).map_err(|e| e.to_string())?;
    let schema = domain.form_schema();
    let schema = schema.ok_or_else(|| format!("\"{}\" has no short form", domain.name()))?;
    print(&format!("{schema:#}\n"))
}

/// A config file as JSON. YAML and JSON become the same document before
/// anything reads it, so the two cannot mean different things.
fn read_config(path: &OsStr) -> Result<Value, String> {
    let path = Path::new(path);
    let shown = path.display();
    let unreadable = |e: std::io::Error| format!("could not read \"{shown}\": {e}");
    // A pipe or a device may never end, and a hook that never answers is one
    // the agent host gives up on and lets the call through.
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(format!("could not read \"{shown}\": it is not a file"));
    }
    let text = std::fs::read_to_string(path).map_err(unreadable)?;
    check_document_size(&text).map_err(|e| e.to_string())?;
    let UniqueKeys(document) = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        serde_json::from_str(&text)
            .map_err(|e| format!("could not read \"{shown}\" as JSON: {e}"))?
    } else {
        serde_yaml::from_str(&text)
            .map_err(|e| format!("could not read \"{shown}\" as YAML: {e}"))?
    };
    Ok(document)
}

fn load(domain: &Domain, document: &Value) -> Result<DomainMatcher, String> {
    domain
        .load(&document.to_string())
        .map_err(|e| format!("{}: {e}", e.reason().as_str()))
}

/// The domain `named`, or else the one whose types the document names. A type
/// several domains share says nothing, and types of two domains are an error.
fn domain_of<'a>(
    document: &Value,
    named: Option<&str>,
    domains: &'a [Domain],
) -> Result<&'a Domain, String> {
    if let Some(name) = named {
        return find(domains, name).map_err(|e| format!("{}: {e}", e.reason().as_str()));
    }
    if let Some(name) = document.get("domain").and_then(Value::as_str) {
        return find(domains, name).map_err(|e| format!("{}: {e}", e.reason().as_str()));
    }
    let mut found: Option<(&Domain, String)> = None;
    for name in types(document) {
        let mut having = domains
            .iter()
            .filter(|d| d.inputs().contains(&name) || d.actions().contains(&name));
        let (Some(domain), None) = (having.next(), having.next()) else {
            continue;
        };
        match &found {
            Some((other, first)) if other.name() != domain.name() => {
                return Err(format!(
                    "DOCUMENT_INVALID: {first} is a type of {} and {name} of {}; \
                     a config has one domain",
                    other.name(),
                    domain.name(),
                ));
            }
            Some(_) => {}
            None => found = Some((domain, name)),
        }
    }
    found.map(|(domain, _)| domain).ok_or_else(|| {
        let names: Vec<_> = domains.iter().map(Domain::name).collect();
        format!(
            "the config names no type that only one domain has; pass --domain ({})",
            names.join(", ")
        )
    })
}

/// Every type the document names, without the prefix. What is beside an
/// `@type` is that type's own config, where a second one is only text.
fn types(document: &Value) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut left = vec![document];
    while let Some(value) = left.pop() {
        match value {
            Value::Object(fields) => {
                if let Some(Value::String(url)) = fields.get("@type") {
                    found.extend(url.rsplit('/').next().map(str::to_owned));
                } else {
                    left.extend(fields.values());
                }
            }
            Value::Array(items) => left.extend(items),
            _ => {}
        }
    }
    found
}

/// `print!` would panic on a closed pipe.
fn print(text: &str) -> Result<ExitCode, String> {
    std::io::stdout()
        .write_all(text.as_bytes())
        .map_err(|e| format!("could not write to stdout: {e}"))?;
    Ok(ExitCode::SUCCESS)
}

/// A line on stderr. If that is closed there is no one left to tell.
fn tell(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn tell_steps(steps: &[TraceStep]) {
    for step in steps {
        tell(&format!(
            "rule {}: {}: {}",
            step.rule, step.result, step.detail
        ));
    }
}
