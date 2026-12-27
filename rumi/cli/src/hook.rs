//! `xuma hook <agent-host> <config>`.
//!
//! Every failure after the agent host is known is answered in that agent
//! host's words, a panic included: both agent hosts let a call through when a
//! hook exits in a way their contract does not name (D-075).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::ExitCode;

use rumi_config::domain::{Answer, Domain, HostAdapter};

use crate::{domains, read_config, tell, tell_steps, Args};

pub fn run(args: &[OsString]) -> ExitCode {
    let domains = domains();
    let name = args.first().and_then(|a| a.to_str()).unwrap_or_default();
    let hosts = || {
        domains
            .iter()
            .flat_map(|d| d.hosts().iter().map(move |h| (d, *h)))
    };
    let Some((domain, host)) = hosts().find(|(_, h)| h.name() == name) else {
        let known: Vec<_> = hosts().map(|(_, h)| h.name()).collect();
        tell(&format!(
            "error: hook needs an agent host: {}",
            known.join(" or ")
        ));
        return ExitCode::from(2);
    };

    let mut payload = Vec::new();
    let read = std::io::stdin().read_to_end(&mut payload);
    let answer = or_failure(host, &payload, || {
        read.map_err(|e| format!("could not read the payload from stdin: {e}"))?;
        decide(domain, host, &args[1..], &payload)
    });

    if let Some(stderr) = &answer.stderr {
        tell(stderr);
    }
    if let Some(stdout) = &answer.stdout {
        if let Err(e) = writeln!(std::io::stdout(), "{stdout}") {
            tell(&format!("could not write the answer: {e}"));
            return ExitCode::from(2);
        }
    }
    ExitCode::from(answer.exit_code)
}

fn decide(
    domain: &Domain,
    host: &dyn HostAdapter,
    args: &[OsString],
    payload: &[u8],
) -> Result<Answer, String> {
    let args = Args::parse(args, &["--trace"])?;
    let document = read_config(args.config()?)?;
    // Rules for one agent host never match on another, and Antigravity takes
    // "no match" as permission. An xDS config names no one host to check.
    if let Some(named) = document.get("host").and_then(serde_json::Value::as_str) {
        if named != host.name() {
            return Err(format!(
                "the rules are for {named}, and this is the hook of {}",
                host.name()
            ));
        }
    }
    let rules = domain
        .load(&document.to_string())
        .map_err(|e| format!("the config did not load: {e}"))?;
    let context = host.context(payload).map_err(|e| e.to_string())?;
    let trace = rules.trace(context).map_err(|e| e.to_string())?;
    if args.trace {
        tell_steps(&trace.steps);
    }
    Ok(host.answer(payload, Ok(trace.result)))
}

/// `decide`'s answer, or the agent host's answer to its failure or panic.
fn or_failure(
    host: &dyn HostAdapter,
    payload: &[u8],
    decide: impl FnOnce() -> Result<Answer, String>,
) -> Answer {
    catch_unwind(AssertUnwindSafe(decide))
        .unwrap_or_else(|_| Err("it failed, which is a bug in it".into()))
        .unwrap_or_else(|reason| host.answer(payload, Err(&format!("xuma: {reason}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command cannot be made to panic from outside, so the one failure
    /// `tests/command.rs` cannot reach is checked here.
    #[test]
    fn a_panic_is_answered_as_a_refusal_by_every_agent_host() {
        let answer = |name: &str, payload: &str| {
            let domains = domains();
            let mut hosts = domains.iter().flat_map(|d| d.hosts());
            let host = hosts.find(|h| h.name() == name).unwrap();
            or_failure(*host, payload.as_bytes(), || panic!("on purpose"))
        };

        let claude_code = answer("claude_code", r#"{"hook_event_name": "PreToolUse"}"#);
        assert_eq!((claude_code.exit_code, claude_code.stdout), (2, None));

        let antigravity = answer("antigravity", r#"{"hookEventName": "PreToolUse"}"#);
        assert_eq!(antigravity.exit_code, 0);
        assert_eq!(antigravity.stdout.unwrap()["decision"], "deny");
    }
}
