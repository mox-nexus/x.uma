//! A matching domain as one value, for hosts whose config and context are JSON.
//!
//! A [`Domain`] is a name for one context shape, the inputs that read it and
//! the actions it accepts. The bindings and the CLI hold a list of them and no
//! other domain code (D-073), so a new domain is a crate that exports one.
//! A Rust host that wants its own context type keeps using the
//! [`Registry`](xuma_core::Registry) directly.
//!
//! ```
//! use serde_json::json;
//!
//! let kv = xuma_config::kv::domain();
//! let rules = kv.load(r#"{"matcherList": {"matchers": [{
//!   "predicate": {"singlePredicate": {
//!     "input": {"name": "role", "typedConfig": {
//!       "@type": "type.googleapis.com/xuma.core.v1.MapInput", "key": "role"}},
//!     "valueMatch": {"exact": "admin"}}},
//!   "onMatch": {"action": {"name": "let-in", "typedConfig": {
//!     "@type": "type.googleapis.com/xuma.core.v1.NamedAction", "name": "allow"}}}}]}}"#).unwrap();
//!
//! let found = rules.evaluate(json!({"role": "admin"})).unwrap();
//! assert_eq!(found.kind(), "action");
//! assert_eq!(found.action().unwrap().name, "let-in");
//! assert_eq!(found.action().unwrap().config["name"], "allow");
//!
//! assert_eq!(rules.evaluate(json!({"role": "guest"})).unwrap().kind(), "no_match");
//! ```

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{json, Value};
use xuma_core::{
    ActionMatchResult, ActionRegistry, ActionRegistryBuilder, EvalSteps, MatchResult, Matcher,
    MatcherError, OnMatchTrace, PredicateTrace, Registry, TreeLookupTrace,
};

use crate::any_resolver::{AnyResolver, AnyResolverBuilder, STRING_LIST};
use crate::convert::convert_matcher;
use crate::form::{self, Form};
use crate::index::{index_actions, ActionIndex};
use crate::protojson::{parse_document, parse_matcher};

/// How deep a context nests at most: `serde_json`'s limit when it parses text.
/// A binding that builds the value itself holds to the same one.
pub const MAX_CONTEXT_DEPTH: usize = 128;

type Loader = Box<dyn Fn(Value) -> Result<DomainMatcher, LoadError> + Send + Sync>;

/// One domain: its name, the types a config may name in it, and its loader.
pub struct Domain {
    name: &'static str,
    inputs: Vec<String>,
    matchers: Vec<String>,
    trees: Vec<String>,
    actions: Vec<String>,
    hosts: Vec<&'static dyn HostAdapter>,
    form: Option<Form>,
    load: Loader,
}

impl Domain {
    /// `read` turns the JSON a host passes into the domain's context. An
    /// action is checked against `actions` at load and returned as data.
    pub fn new<Ctx: Send + Sync + 'static, A: Clone + Send + Sync + 'static>(
        name: &'static str,
        registry: Registry<Ctx>,
        actions: ActionRegistry<A>,
        resolver: AnyResolver,
        read: fn(Value) -> Result<Ctx, ContextError>,
    ) -> Self {
        let mut matchers = registry.matcher_type_urls();
        // The converter reads this one itself, so no registry holds it.
        matchers.extend(resolver.contains(STRING_LIST).then_some(STRING_LIST));
        Self {
            name,
            inputs: sorted(registry.input_type_urls()),
            matchers: sorted(matchers),
            trees: sorted(registry.tree_type_urls()),
            actions: sorted(actions.type_urls()),
            hosts: Vec::new(),
            form: None,
            load: Box::new(move |document| {
                load(&registry, &actions, &resolver, read, document).map_err(LoadError::from)
            }),
        }
    }

    /// Add an agent host whose hook the `xuma` command can answer with this
    /// domain's rules.
    #[must_use]
    pub fn with_host(mut self, host: &'static dyn HostAdapter) -> Self {
        self.hosts.push(host);
        self
    }

    /// Let a config of this domain be written in the authoring form (D-081).
    #[must_use]
    pub fn with_form(mut self, form: Form) -> Self {
        self.form = Some(form);
        self
    }

    /// The agent hosts this domain answers, in the order they were added.
    #[must_use]
    pub fn hosts(&self) -> &[&'static dyn HostAdapter] {
        &self.hosts
    }

    /// The name a host passes to pick this domain.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The input types a config may name, sorted.
    #[must_use]
    pub fn inputs(&self) -> &[String] {
        &self.inputs
    }

    /// The types a predicate's `customMatch` may name, sorted.
    #[must_use]
    pub fn matchers(&self) -> &[String] {
        &self.matchers
    }

    /// The types a tree's `customMatch` may name, sorted.
    #[must_use]
    pub fn trees(&self) -> &[String] {
        &self.trees
    }

    /// The action types a config may name, sorted.
    #[must_use]
    pub fn actions(&self) -> &[String] {
        &self.actions
    }

    /// Load an `xds.type.matcher.v3.Matcher` written in protojson, or a config
    /// in the authoring form, where the domain has one.
    ///
    /// # Errors
    ///
    /// [`LoadError`], whose `reason` says what is wrong with the document.
    pub fn load(&self, document: &str) -> Result<DomainMatcher, LoadError> {
        (self.load)(self.to_xds(parse_document(document)?)?)
    }

    /// A JSON Schema for the authoring form, where the domain has one. It is an
    /// aid to writing: every document that loads is valid against it, and some
    /// that are valid do not load.
    #[must_use]
    pub fn form_schema(&self) -> Option<Value> {
        self.form.as_ref().map(|form| form::schema(self.name, form))
    }

    /// `document` in the xDS form: what an authoring form compiles to, or the
    /// document itself. What it compiles to can change between releases; what
    /// that means cannot.
    ///
    /// # Errors
    ///
    /// [`LoadError`] if it is an authoring form that breaks a rule of the form.
    pub fn to_xds(&self, document: Value) -> Result<Value, LoadError> {
        if form::is_form(&document) {
            form::compile(self.name, self.form.as_ref(), &document)
        } else {
            Ok(document)
        }
    }
}

impl fmt::Debug for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Domain")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// One agent host's side of a hook (D-075): its payload in, its answer out.
///
/// The name freezes. The bytes do not: they follow the agent host's own
/// documented contract.
pub trait HostAdapter: Sync {
    /// The agent host's name, as a hook command gives it.
    fn name(&self) -> &'static str;

    /// The domain's context for a payload as the agent host sent it.
    ///
    /// # Errors
    ///
    /// [`ContextError`] if the bytes are not this agent host's payload.
    fn context(&self, payload: &[u8]) -> Result<Value, ContextError>;

    /// The agent host's answer to `payload`. `Err` holds why it could not be
    /// evaluated: the config did not load, the payload was not readable, or
    /// the program failed. `payload` is then whatever was read.
    fn answer(&self, payload: &[u8], found: Result<DomainMatch<'_>, &str>) -> Answer;
}

/// What a hook command writes and how it exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The one JSON object for stdout, or nothing. Agent hosts parse stdout
    /// strictly, so nothing else may be written there.
    pub stdout: Option<Value>,
    /// Text for stderr.
    pub stderr: Option<String>,
    /// The process exit code.
    pub exit_code: u8,
}

/// The domain called `name`.
///
/// # Errors
///
/// [`LoadError`] with [`LoadReason::UnknownDomain`], naming those there are.
pub fn find<'a>(domains: &'a [Domain], name: &str) -> Result<&'a Domain, LoadError> {
    domains.iter().find(|d| d.name == name).ok_or_else(|| {
        let available: Vec<_> = domains.iter().map(Domain::name).collect();
        LoadError {
            reason: LoadReason::UnknownDomain,
            message: format!(
                "unknown domain \"{name}\"; this build has {}",
                available.join(", ")
            ),
            metadata: metadata([("domain", json!(name)), ("available", json!(available))]),
        }
    })
}

fn sorted(urls: Vec<&str>) -> Vec<String> {
    let mut urls: Vec<String> = urls.into_iter().map(str::to_owned).collect();
    urls.sort();
    urls
}

fn load<Ctx: Send + Sync + 'static, A: Clone + Send + Sync + 'static>(
    registry: &Registry<Ctx>,
    accepted: &ActionRegistry<A>,
    resolver: &AnyResolver,
    read: fn(Value) -> Result<Ctx, ContextError>,
    document: Value,
) -> Result<DomainMatcher, MatcherError> {
    let proto = parse_matcher(resolver, document)?;
    let indexed = index_actions(convert_matcher(&proto, resolver)?);

    let mut actions = Vec::with_capacity(indexed.table.len());
    for (index, action) in (0..).zip(indexed.table) {
        accepted.resolve(&action)?;
        if action.name.is_empty() {
            return Err(MatcherError::EmptyIdentifier {
                what: "the name of an action's typed extension config",
            });
        }
        actions.push(MatchedAction {
            index,
            name: action.name,
            type_url: action.type_url,
            config: action.config,
        });
    }

    let matcher = registry.load_matcher(indexed.ir)?;
    matcher.validate()?;
    Ok(DomainMatcher {
        actions,
        fallback: indexed.fallback,
        rules: Box::new(Rules { matcher, read }),
    })
}

/// The engine's matcher with its context type erased, so one host type can
/// hold a matcher of any domain.
trait Evaluate: Send + Sync {
    fn evaluate(&self, context: Value) -> Result<ActionMatchResult<ActionIndex>, ContextError>;
    fn trace(&self, context: Value) -> Result<Traced, ContextError>;
}

type Traced = (ActionMatchResult<ActionIndex>, Vec<TraceStep>);

struct Rules<Ctx> {
    matcher: Matcher<Ctx, ActionIndex>,
    read: fn(Value) -> Result<Ctx, ContextError>,
}

impl<Ctx: Send + Sync + 'static> Evaluate for Rules<Ctx> {
    fn evaluate(&self, context: Value) -> Result<ActionMatchResult<ActionIndex>, ContextError> {
        Ok(self.matcher.evaluate(&(self.read)(context)?))
    }

    fn trace(&self, context: Value) -> Result<Traced, ContextError> {
        let trace = self.matcher.evaluate_with_trace(&(self.read)(context)?);
        let steps = trace_steps(&trace.steps);
        Ok((trace.result, steps))
    }
}

/// A loaded rule set of one domain. Immutable, and safe to share.
pub struct DomainMatcher {
    actions: Vec<MatchedAction>,
    fallback: Vec<bool>,
    rules: Box<dyn Evaluate>,
}

impl DomainMatcher {
    /// Every action the document holds, at the position its `index` says.
    #[must_use]
    pub fn actions(&self) -> &[MatchedAction] {
        &self.actions
    }

    /// Match one context.
    ///
    /// # Errors
    ///
    /// [`ContextError`] if the value is not the domain's context.
    pub fn evaluate(&self, context: Value) -> Result<DomainMatch<'_>, ContextError> {
        Ok(self.found(&self.rules.evaluate(context)?))
    }

    /// Match one context and say what each rule did.
    ///
    /// # Errors
    ///
    /// As [`evaluate`](Self::evaluate).
    pub fn trace(&self, context: Value) -> Result<Trace<'_>, ContextError> {
        let (result, steps) = self.rules.trace(context)?;
        Ok(Trace {
            result: self.found(&result),
            steps,
        })
    }

    fn found(&self, result: &ActionMatchResult<ActionIndex>) -> DomainMatch<'_> {
        match result {
            ActionMatchResult::Action(index) => DomainMatch::Action {
                action: &self.actions[index.0 as usize],
                fallback: self.fallback[index.0 as usize],
            },
            ActionMatchResult::NoMatch => DomainMatch::NoMatch,
            ActionMatchResult::Undecided => DomainMatch::Undecided,
        }
    }
}

impl fmt::Debug for DomainMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DomainMatcher")
            .field("actions", &self.actions)
            .finish_non_exhaustive()
    }
}

/// The action a match ended in, as the document wrote it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MatchedAction {
    /// Its position among the document's actions.
    pub index: u32,
    /// The `TypedExtensionConfig` name: a label, which two actions may share.
    pub name: String,
    /// The action's type, without the `type.googleapis.com/` prefix.
    pub type_url: String,
    /// The action's fields in protojson; a field at its default is left out.
    pub config: Value,
}

/// How a match ended: the client surface's `ActionMatchResult` (D-070).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum DomainMatch<'a> {
    /// A rule, or an `on_no_match`, gave an action.
    Action {
        /// The action.
        action: &'a MatchedAction,
        /// Whether it came from an `on_no_match`, at any level.
        fallback: bool,
    },
    /// No rule matched and there was no fallback.
    NoMatch,
    /// A required value was absent, so nothing was decided (D-069).
    Undecided,
}

impl<'a> DomainMatch<'a> {
    /// `"action"`, `"no_match"` or `"undecided"`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Action { .. } => "action",
            Self::NoMatch => "no_match",
            Self::Undecided => "undecided",
        }
    }

    /// The action, if the match ended in one.
    #[must_use]
    pub fn action(&self) -> Option<&'a MatchedAction> {
        match self {
            Self::Action { action, .. } => Some(action),
            Self::NoMatch | Self::Undecided => None,
        }
    }

    /// Whether the action came from an `on_no_match`, at any level.
    #[must_use]
    pub fn fallback(&self) -> bool {
        matches!(self, Self::Action { fallback: true, .. })
    }

    /// The result as the JSON every host prints: `{kind, action, fallback}`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind(),
            "action": self.action().map(|a| json!({
                "index": a.index,
                "name": a.name,
                "type_url": a.type_url,
                "config": a.config,
            })),
            "fallback": self.fallback(),
        })
    }
}

/// A match and what each rule did on the way to it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Trace<'a> {
    /// Equal to what [`DomainMatcher::evaluate`] returns.
    pub result: DomainMatch<'a>,
    /// One step per rule tried, in order. For a tree, one per entry tried,
    /// unless it tried one and that entry holds a matcher: then the steps are
    /// that matcher's.
    pub steps: Vec<TraceStep>,
}

/// What one rule did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TraceStep {
    /// The rule's position in its list, or the attempt's in a tree.
    pub rule: usize,
    /// `"matched"`, `"no_match"` or `"undecided"`.
    pub result: &'static str,
    /// Text for a person. Its wording is not contract.
    pub detail: String,
}

/// A tree does a lookup and evaluates no predicate, so its steps are the
/// entries it tried (D-055); a lookup that selected none is one step.
fn trace_steps(steps: &EvalSteps<ActionIndex>) -> Vec<TraceStep> {
    let step = |rule, result, detail| TraceStep {
        rule,
        result,
        detail,
    };
    match steps {
        EvalSteps::List(list) => list
            .iter()
            .map(|s| {
                let predicate = &s.predicate_trace;
                step(s.index, outcome(predicate.result()), describe(predicate))
            })
            .collect(),
        EvalSteps::Tree(lookup) if nested(lookup).is_some() => {
            nested(lookup).map(trace_steps).unwrap_or_default()
        }
        EvalSteps::Tree(lookup) if !lookup.attempts.is_empty() => lookup
            .attempts
            .iter()
            .enumerate()
            .map(|(rule, attempt)| {
                let entry = &attempt.matched_key;
                step(
                    rule,
                    "matched",
                    format!("{} selects entry {entry:?}", lookup.input),
                )
            })
            .collect(),
        EvalSteps::Tree(lookup) => {
            let detail = match &lookup.key {
                Some(key) => format!("{} = {key:?} selects no entry", lookup.input),
                None => format!("{} is absent", lookup.input),
            };
            vec![step(0, "no_match", detail)]
        }
        other => vec![step(0, "no_match", format!("{other:?}"))],
    }
}

/// What happened under the one entry a lookup tried, if it holds a matcher.
fn nested(lookup: &TreeLookupTrace<ActionIndex>) -> Option<&EvalSteps<ActionIndex>> {
    match &lookup.attempts[..] {
        [attempt] => match &attempt.on_match {
            OnMatchTrace::Nested(trace) => Some(&trace.steps),
            _ => None,
        },
        _ => None,
    }
}

fn outcome(result: MatchResult) -> &'static str {
    match result {
        MatchResult::Matched => "matched",
        MatchResult::NoMatch => "no_match",
        MatchResult::Undecided => "undecided",
    }
}

/// A predicate in one line: what each input read, and against what. The value
/// read is the point, since a rule that never fires usually read nothing.
fn describe(predicate: &PredicateTrace) -> String {
    let all = |name: &str, children: &[PredicateTrace]| {
        let children: Vec<_> = children.iter().map(describe).collect();
        format!("{name}({})", children.join(", "))
    };
    match predicate {
        PredicateTrace::Single {
            result,
            input,
            data,
            matcher,
        } => format!("{input} = {data} vs {matcher}: {}", outcome(*result)),
        PredicateTrace::And { children, .. } => all("and", children),
        PredicateTrace::Or { children, .. } => all("or", children),
        PredicateTrace::Not { inner, .. } => format!("not({})", describe(inner)),
        other => format!("{other:?}"),
    }
}

/// What a program branches on when a config does not load. The set can grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadReason {
    /// No domain has that name.
    UnknownDomain,
    /// The document is not a valid matcher.
    DocumentInvalid,
    /// It names a type the domain does not have.
    UnknownTypeUrl,
    /// An input's value cannot be read by its matcher.
    IncompatibleTypes,
    /// A regex does not compile.
    InvalidPattern,
    /// It is over a load-time budget.
    LimitExceeded,
    /// It uses a part of the xDS API that x.uma does not implement.
    Unsupported,
}

impl LoadReason {
    /// The reason as the bindings and the CLI spell it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownDomain => "UNKNOWN_DOMAIN",
            Self::DocumentInvalid => "DOCUMENT_INVALID",
            Self::UnknownTypeUrl => "UNKNOWN_TYPE_URL",
            Self::IncompatibleTypes => "INCOMPATIBLE_TYPES",
            Self::InvalidPattern => "INVALID_PATTERN",
            Self::LimitExceeded => "LIMIT_EXCEEDED",
            Self::Unsupported => "UNSUPPORTED",
        }
    }
}

/// The config is wrong. `metadata` holds every value the message mentions.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadError {
    reason: LoadReason,
    message: String,
    metadata: BTreeMap<&'static str, Value>,
}

impl LoadError {
    /// What went wrong, to branch on.
    #[must_use]
    pub fn reason(&self) -> LoadReason {
        self.reason
    }

    /// The values the message mentions.
    #[must_use]
    pub fn metadata(&self) -> &BTreeMap<&'static str, Value> {
        &self.metadata
    }
}

impl LoadError {
    /// A document that breaks a rule of its form, at `at`.
    pub(crate) fn at(at: &str, why: &str) -> Self {
        Self {
            reason: LoadReason::DocumentInvalid,
            message: format!("{at}: {why}"),
            metadata: metadata([("at", json!(at)), ("detail", json!(why))]),
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LoadError {}

impl From<MatcherError> for LoadError {
    fn from(error: MatcherError) -> Self {
        use LoadReason as R;
        use MatcherError as E;

        let message = error.to_string();
        let limit = |what: &str, count: usize, max: usize| {
            (
                R::LimitExceeded,
                metadata([
                    ("limit", json!(what)),
                    ("count", json!(count)),
                    ("max", json!(max)),
                ]),
            )
        };
        let (reason, metadata) = match error {
            E::DepthExceeded { depth, max } => limit("depth", depth, max),
            E::TooManyPredicatesPerEvaluation { count, max } => {
                limit("predicates_per_evaluation", count, max)
            }
            E::TooManyDocumentPredicates { count, max } => limit("document_predicates", count, max),
            E::TooManyRegexes { count, max } => limit("regexes", count, max),
            E::TooManyTreeEntries { count, max } => limit("tree_entries", count, max),
            E::DocumentTooLarge { bytes, max } => limit("document_bytes", bytes, max),
            E::PatternTooLong { len, max } => limit("pattern_length", len, max),
            E::InvalidPattern { pattern, source } => (
                R::InvalidPattern,
                metadata([("pattern", json!(pattern)), ("detail", json!(source))]),
            ),
            E::UnknownTypeUrl {
                type_url,
                mut available,
                ..
            } => {
                available.sort();
                (
                    R::UnknownTypeUrl,
                    metadata([
                        ("type_url", json!(type_url)),
                        ("available", json!(available)),
                    ]),
                )
            }
            E::IncompatibleTypes {
                input_type,
                matcher_types,
            } => (
                R::IncompatibleTypes,
                metadata([
                    ("input_type", json!(input_type)),
                    ("matcher_types", json!(matcher_types)),
                ]),
            ),
            E::Unsupported { source } => (R::Unsupported, metadata([("detail", json!(source))])),
            E::DuplicateTreeKey { key } => (R::DocumentInvalid, metadata([("key", json!(key))])),
            E::EmptyIdentifier { what } => (R::DocumentInvalid, metadata([("empty", json!(what))])),
            E::InvalidConfig { source } => {
                (R::DocumentInvalid, metadata([("detail", json!(source))]))
            }
            // `MatcherError` can gain variants; an unmapped one is still a
            // document that did not load.
            _ => (R::DocumentInvalid, BTreeMap::new()),
        };
        Self {
            reason,
            message,
            metadata,
        }
    }
}

/// The value passed to a match is not the domain's context.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextError {
    message: String,
    metadata: BTreeMap<&'static str, Value>,
}

impl ContextError {
    /// `metadata` holds every value the message mentions.
    pub fn new<const N: usize>(
        message: impl Into<String>,
        values: [(&'static str, Value); N],
    ) -> Self {
        Self {
            message: message.into(),
            metadata: metadata(values),
        }
    }

    /// The one reason a context is refused, as the bindings and CLI spell it.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        "CONTEXT_INVALID"
    }

    /// The values the message mentions.
    #[must_use]
    pub fn metadata(&self) -> &BTreeMap<&'static str, Value> {
        &self.metadata
    }
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ContextError {}

fn metadata<const N: usize>(values: [(&'static str, Value); N]) -> BTreeMap<&'static str, Value> {
    values.into_iter().collect()
}

struct NamedActionFactory;

impl xuma_core::ActionFactory<()> for NamedActionFactory {
    type Config = crate::xuma::core::v1::NamedAction;

    /// An empty name is refused: the rule would fire and say nothing.
    fn from_config(config: Self::Config) -> Result<(), MatcherError> {
        if config.name.is_empty() {
            return Err(MatcherError::EmptyIdentifier {
                what: "action name",
            });
        }
        Ok(())
    }
}

/// The actions of a domain with no action type of its own:
/// `xuma.core.v1.NamedAction`.
#[must_use]
pub fn named_actions() -> ActionRegistry<()> {
    ActionRegistryBuilder::new()
        .action::<NamedActionFactory>("xuma.core.v1.NamedAction")
        .build()
}

/// The config types every domain shares.
#[must_use]
pub fn core_types() -> AnyResolverBuilder {
    AnyResolverBuilder::new()
        .register_core_matchers()
        .register::<crate::xuma::core::v1::NamedAction>("xuma.core.v1.NamedAction")
}
