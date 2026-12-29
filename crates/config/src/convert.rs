//! Converts proto `Matcher` → `MatcherIr<TypedExtensionConfig>`.
//!
//! Walks the xDS proto matcher tree and produces the x.uma config types that
//! can be loaded through [`Registry::load_typed_matcher()`](xuma_core::Registry::load_typed_matcher).
//!
//! # Proto → Config mapping
//!
//! | Proto type | Config type |
//! |-----------|-------------|
//! | `Matcher` | `MatcherIr<TypedExtensionConfig>` |
//! | `MatcherList.FieldMatcher` | `FieldMatcherIr<TypedExtensionConfig>` |
//! | `Predicate` | `PredicateIr` |
//! | `SinglePredicate` | `SinglePredicateIr` |
//! | `StringMatcher` | `ValueMatchIr::BuiltIn(StringMatchSpec)` |
//! | `TypedExtensionConfig` (matcher) | `ValueMatchIr::Custom(TypedExtensionConfig)` |
//! | `TypedExtensionConfig` (input) | `SinglePredicateIr.input`, the `Any` unpacked to a `Value` |
//! | `OnMatch::Action` | `OnMatchIr::Action { action: TypedExtensionConfig }` |
//! | `OnMatch::Matcher` | `OnMatchIr::Matcher { matcher: Box<...> }` |

use xuma_core::{
    ActionRegistry, FieldMatcherIr, Matcher, MatcherError, MatcherIr, MatcherKindIr, MatcherTreeIr,
    OnMatchIr, PredicateIr, Registry, SinglePredicateIr, StringMatchSpec, TreeTypeIr,
    TypedExtensionConfig, ValueMatchIr, MAX_DEPTH,
};

use prost::Message;

use crate::any_resolver::{payload, AnyResolver, STRING_LIST};
use crate::xds::r#type::matcher::v3 as proto_matcher;

/// Load a proto `Matcher` into a runtime `Matcher<Ctx, A>`.
///
/// This is the one-shot convenience function for the full proto → runtime path:
///
/// 1. **Convert** proto `Matcher` → `MatcherIr<TypedExtensionConfig>` (via [`convert_matcher`])
/// 2. **Load** config through the [`Registry`] → runtime `Matcher<Ctx, A>`
///
/// # Example
///
/// ```ignore
/// let matcher = load_proto_matcher(&registry, &actions, &resolver, proto)?;
/// let result = matcher.evaluate(&ctx);
/// ```
///
/// # Errors
///
/// Returns [`MatcherError`] if the proto structure is invalid, an `Any` payload
/// can't be decoded, a type URL isn't registered in the `Registry` or
/// `ActionRegistry`, or validation fails (e.g., depth > 32).
pub fn load_proto_matcher<Ctx, A>(
    registry: &Registry<Ctx>,
    actions: &ActionRegistry<A>,
    resolver: &AnyResolver,
    proto: &proto_matcher::Matcher,
) -> Result<Matcher<Ctx, A>, MatcherError>
where
    Ctx: 'static,
    A: Clone + Send + Sync + 'static,
{
    let config = convert_matcher(proto, resolver)?;
    registry.load_typed_matcher(config, actions)
}

/// Convert a proto `Matcher` into a `MatcherIr<TypedExtensionConfig>`.
///
/// The `AnyResolver` decodes `google.protobuf.Any` payloads in
/// `TypedExtensionConfig` messages into `serde_json::Value` for the registry.
///
/// # Supported matcher types
///
/// `MatcherList` (linear first-match-wins) and `MatcherTree` (exact or
/// longest-prefix map lookup, or an extension's `custom_match`).
///
/// # Errors
///
/// - [`MatcherError::InvalidConfig`] for missing required fields
/// - [`MatcherError::UnknownTypeUrl`] if `AnyResolver` can't decode a type
/// - [`MatcherError::DepthExceeded`] if matchers nest past [`MAX_DEPTH`]
pub fn convert_matcher(
    matcher: &proto_matcher::Matcher,
    resolver: &AnyResolver,
) -> Result<MatcherIr<TypedExtensionConfig>, MatcherError> {
    convert_matcher_at(matcher, resolver, 1)
}

/// `depth` bounds this walk itself. A matcher under a tree's `custom_match`
/// sits in an `Any` of its own, so the decoder's recursion limit starts over
/// at each one and does not bound the whole.
fn convert_matcher_at(
    matcher: &proto_matcher::Matcher,
    resolver: &AnyResolver,
    depth: usize,
) -> Result<MatcherIr<TypedExtensionConfig>, MatcherError> {
    if depth > MAX_DEPTH {
        return Err(MatcherError::DepthExceeded {
            depth,
            max: MAX_DEPTH,
        });
    }
    let kind = match &matcher.matcher_type {
        Some(proto_matcher::matcher::MatcherType::MatcherList(list)) => MatcherKindIr::List(
            list.matchers
                .iter()
                .map(|fm| convert_field_matcher(fm, resolver, depth))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(proto_matcher::matcher::MatcherType::MatcherTree(tree)) => {
            MatcherKindIr::Tree(convert_matcher_tree(tree, resolver, depth)?)
        }
        None => {
            return Err(MatcherError::InvalidConfig {
                source: "Matcher has no matcher_type set".into(),
            });
        }
    };

    let on_no_match = matcher
        .on_no_match
        .as_deref()
        .map(|om| convert_on_match(om, resolver, depth))
        .transpose()?;

    Ok(MatcherIr { kind, on_no_match })
}

/// Convert a proto `MatcherTree`.
///
/// Entries route through [`convert_on_match`] rather than reimplementing it, so
/// a tree inherits the same `keep_matching` refusal and nested-matcher handling
/// a list entry gets.
fn convert_matcher_tree(
    tree: &proto_matcher::matcher::MatcherTree,
    resolver: &AnyResolver,
    depth: usize,
) -> Result<MatcherTreeIr<TypedExtensionConfig>, MatcherError> {
    use proto_matcher::matcher::matcher_tree::TreeType;

    let input = tree
        .input
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "matcherTree: 'input' is required".into(),
        })?;
    let input = resolver.resolve(input)?;

    let convert_map = |map: &proto_matcher::matcher::matcher_tree::MatchMap| {
        // A `HashMap` iterates in an unspecified order. Sorting makes the
        // loaded config a deterministic function of the document, which
        // matters because a duplicate-key error should name the same key on
        // every run.
        let mut entries: Vec<_> = map.map.iter().collect();
        entries.sort_by(|(a, _), (b, _)| a.cmp(b));
        entries
            .into_iter()
            .map(|(key, om)| convert_on_match(om, resolver, depth).map(|om| (key.clone(), om)))
            .collect::<Result<Vec<_>, _>>()
    };

    let tree_type = match &tree.tree_type {
        Some(TreeType::ExactMatchMap(map)) => TreeTypeIr::ExactMatchMap(convert_map(map)?),
        Some(TreeType::PrefixMatchMap(map)) => TreeTypeIr::PrefixMatchMap(convert_map(map)?),
        Some(TreeType::CustomMatch(ext)) => {
            let (lookup, entries) = resolver.resolve_tree(ext)?;
            let entries = entries
                .into_iter()
                .map(|(label, om)| {
                    let om = om.ok_or_else(|| MatcherError::InvalidConfig {
                        source: format!("matcherTree: customMatch entry {label} has no onMatch"),
                    })?;
                    Ok((label, convert_on_match(&om, resolver, depth)?))
                })
                .collect::<Result<Vec<_>, _>>()?;
            TreeTypeIr::Custom { lookup, entries }
        }
        None => {
            // Fail closed. An empty tree matches nothing, so it would fall
            // straight through to onNoMatch and silently turn a deny rule into
            // whatever the fallback says.
            return Err(MatcherError::InvalidConfig {
                source: "matcherTree: one of 'exactMatchMap', 'prefixMatchMap' or \
                         'customMatch' is required"
                    .into(),
            });
        }
    };

    Ok(MatcherTreeIr {
        input,
        tree: tree_type,
    })
}

fn convert_field_matcher(
    fm: &proto_matcher::matcher::matcher_list::FieldMatcher,
    resolver: &AnyResolver,
    depth: usize,
) -> Result<FieldMatcherIr<TypedExtensionConfig>, MatcherError> {
    let predicate = fm
        .predicate
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "FieldMatcher has no predicate".into(),
        })?;

    let on_match = fm
        .on_match
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "FieldMatcher has no on_match".into(),
        })?;

    Ok(FieldMatcherIr {
        predicate: convert_predicate(predicate, resolver)?,
        on_match: convert_on_match(on_match, resolver, depth)?,
    })
}

fn convert_predicate(
    pred: &proto_matcher::matcher::matcher_list::Predicate,
    resolver: &AnyResolver,
) -> Result<PredicateIr, MatcherError> {
    use proto_matcher::matcher::matcher_list::predicate::MatchType;

    let match_type = pred
        .match_type
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "Predicate has no match_type".into(),
        })?;

    match match_type {
        MatchType::SinglePredicate(sp) => convert_single_predicate(sp, resolver),
        MatchType::OrMatcher(list) => {
            let predicates = list
                .predicate
                .iter()
                .map(|p| convert_predicate(p, resolver))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(PredicateIr::Or { predicates })
        }
        MatchType::AndMatcher(list) => {
            let predicates = list
                .predicate
                .iter()
                .map(|p| convert_predicate(p, resolver))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(PredicateIr::And { predicates })
        }
        MatchType::NotMatcher(inner) => {
            let predicate = convert_predicate(inner, resolver)?;
            Ok(PredicateIr::Not {
                predicate: Box::new(predicate),
            })
        }
    }
}

fn convert_single_predicate(
    sp: &proto_matcher::matcher::matcher_list::predicate::SinglePredicate,
    resolver: &AnyResolver,
) -> Result<PredicateIr, MatcherError> {
    let input_ext = sp
        .input
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "SinglePredicate has no input".into(),
        })?;
    let input = resolver.resolve(input_ext)?;

    use proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher as ProtoMatcher;

    let matcher_oneof = sp
        .matcher
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            // Names the fields, so the error says what to write rather than
            // what is absent. The fixtures pin this wording.
            source: "singlePredicate: one of 'valueMatch' or 'customMatch' is required".into(),
        })?;

    let matcher = match matcher_oneof {
        ProtoMatcher::ValueMatch(string_matcher) => convert_string_matcher(string_matcher)?,
        ProtoMatcher::CustomMatch(ext) if payload(ext)?.0 == STRING_LIST => {
            return convert_string_list(input, payload(ext)?.1);
        }
        ProtoMatcher::CustomMatch(ext) => {
            let typed = resolver.resolve(ext)?;
            ValueMatchIr::Custom(typed)
        }
    };

    Ok(PredicateIr::Single(SinglePredicateIr { input, matcher }))
}

/// A `ListStringMatcher` is an `or` of string matches on one input, so it
/// loads as one, and every pattern counts against the budgets (D-079).
fn convert_string_list(
    input: TypedExtensionConfig,
    bytes: &[u8],
) -> Result<PredicateIr, MatcherError> {
    let list = proto_matcher::ListStringMatcher::decode(bytes).map_err(|e| {
        MatcherError::InvalidConfig {
            source: format!("proto decode failed for {STRING_LIST}: {e}"),
        }
    })?;
    if list.patterns.is_empty() {
        return Err(MatcherError::InvalidConfig {
            source: "ListStringMatcher needs at least one of 'patterns'".into(),
        });
    }
    let predicates = list
        .patterns
        .iter()
        .map(|pattern| {
            Ok(PredicateIr::Single(SinglePredicateIr {
                input: input.clone(),
                matcher: convert_string_matcher(pattern)?,
            }))
        })
        .collect::<Result<Vec<_>, MatcherError>>()?;
    Ok(PredicateIr::Or { predicates })
}

fn convert_string_matcher(sm: &proto_matcher::StringMatcher) -> Result<ValueMatchIr, MatcherError> {
    use proto_matcher::string_matcher::MatchPattern;

    let pattern = sm
        .match_pattern
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "StringMatcher has no match_pattern".into(),
        })?;
    let spec = match pattern {
        MatchPattern::Exact(s) => StringMatchSpec::Exact(s.clone()),
        MatchPattern::Prefix(s) => StringMatchSpec::Prefix(s.clone()),
        MatchPattern::Suffix(s) => StringMatchSpec::Suffix(s.clone()),
        MatchPattern::Contains(s) => StringMatchSpec::Contains(s.clone()),
        MatchPattern::SafeRegex(re) => StringMatchSpec::Regex(re.regex.clone()),
        MatchPattern::Custom(_) => {
            return Err(MatcherError::Unsupported {
                source: "Custom StringMatcher extensions not yet supported".into(),
            })
        }
    };
    Ok(ValueMatchIr::BuiltIn {
        spec,
        ignore_case: sm.ignore_case,
    })
}

fn convert_on_match(
    om: &proto_matcher::matcher::OnMatch,
    resolver: &AnyResolver,
    depth: usize,
) -> Result<OnMatchIr<TypedExtensionConfig>, MatcherError> {
    use proto_matcher::matcher::on_match::OnMatch as ProtoOnMatch;

    // `keep_matching` is deferred, not implemented (PLAN.md F2). Accepting and
    // ignoring it would let a config read one way and behave another.
    if om.keep_matching {
        return Err(MatcherError::Unsupported {
            source: "keep_matching is not implemented. In xDS it records the action and \
                     continues evaluating; this engine returns the first match. Accepting \
                     the field would give a different answer than the config asks for, so \
                     it is refused. Remove it, or restructure the rule."
                .into(),
        });
    }

    let on_match = om
        .on_match
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: "OnMatch has no on_match variant set".into(),
        })?;

    match on_match {
        ProtoOnMatch::Action(ext) => {
            let typed = resolver.resolve(ext)?;
            Ok(OnMatchIr::Action { action: typed })
        }
        ProtoOnMatch::Matcher(nested) => {
            let config = convert_matcher_at(nested, resolver, depth + 1)?;
            Ok(OnMatchIr::Matcher {
                matcher: Box::new(config),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    /// The field matchers of a converted config. Panics on a tree — the
    /// callers here all build lists.
    fn list_of<A>(config: &MatcherIr<A>) -> &[FieldMatcherIr<A>] {
        match &config.kind {
            MatcherKindIr::List(l) => l,
            MatcherKindIr::Tree(_) => panic!("expected a list matcher"),
        }
    }

    use super::*;
    use crate::any_resolver::AnyResolverBuilder;
    use crate::xds::core::v3::TypedExtensionConfig;

    fn make_any<T: Message>(type_url: &str, msg: &T) -> prost_types::Any {
        prost_types::Any {
            type_url: type_url.into(),
            value: msg.encode_to_vec().into(),
        }
    }

    fn make_ext<T: Message>(name: &str, type_url: &str, msg: &T) -> TypedExtensionConfig {
        TypedExtensionConfig {
            name: name.into(),
            typed_config: Some(make_any(type_url, msg)),
        }
    }

    fn test_resolver() -> AnyResolver {
        AnyResolverBuilder::new()
            .register::<crate::xuma::core::v1::MapInput>("xuma.core.v1.MapInput")
            .register::<crate::xuma::core::v1::NamedAction>("xuma.core.v1.NamedAction")
            .build()
    }

    #[test]
    fn convert_simple_exact_match() {
        let resolver = test_resolver();

        let input_config = crate::xuma::core::v1::MapInput {
            key: "role".into(),
            ..Default::default()
        };
        let action_config = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "allow".into(),
        };

        let proto = proto_matcher::Matcher {
            on_no_match: None,
            matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                proto_matcher::matcher::MatcherList {
                    matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                        predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                            match_type: Some(
                                proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                                    proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                                        input: Some(make_ext("input", "xuma.core.v1.MapInput", &input_config)),
                                        matcher: Some(
                                            proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                                proto_matcher::StringMatcher {
                                                    ignore_case: false,
                                                    match_pattern: Some(
                                                        proto_matcher::string_matcher::MatchPattern::Exact("admin".into()),
                                                    ),
                                                },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                        on_match: Some(proto_matcher::matcher::OnMatch {
                            keep_matching: false,
                            on_match: Some(
                                proto_matcher::matcher::on_match::OnMatch::Action(
                                    make_ext("action", "xuma.core.v1.NamedAction", &action_config),
                                ),
                            ),
                        }),
                    }],
                },
            )),
        };

        let config = convert_matcher(&proto, &resolver).unwrap();
        assert_eq!(list_of(&config).len(), 1);
        assert!(config.on_no_match.is_none());

        match &list_of(&config)[0].predicate {
            PredicateIr::Single(sp) => {
                assert_eq!(sp.input.type_url, "xuma.core.v1.MapInput");
                assert_eq!(sp.input.config["key"], "role");
            }
            other => panic!("expected Single, got {other:?}"),
        }

        match &list_of(&config)[0].on_match {
            OnMatchIr::Action { action } => {
                assert_eq!(action.type_url, "xuma.core.v1.NamedAction");
                assert_eq!(action.config["name"], "allow");
            }
            other => panic!("expected Action, got {other:?}"),
        }
    }

    /// Each level is an `Any` inside the last, so no decoder's recursion limit
    /// sees the whole and only the walk can refuse it.
    #[test]
    fn nesting_through_a_custom_tree_is_bounded() {
        use proto_matcher::{int64_range_matcher::RangeMatcher, matcher as m};

        let resolver = AnyResolverBuilder::new()
            .register_core_matchers()
            .register::<crate::xuma::core::v1::MapInput>("xuma.core.v1.MapInput")
            .build();
        let mut matcher = proto_matcher::Matcher::default();
        for _ in 0..5_000 {
            let ranges = proto_matcher::Int64RangeMatcher {
                range_matchers: vec![RangeMatcher {
                    ranges: vec![crate::xds::r#type::v3::Int64Range { start: 0, end: 1 }],
                    on_match: Some(m::OnMatch {
                        keep_matching: false,
                        on_match: Some(m::on_match::OnMatch::Matcher(Box::new(matcher))),
                    }),
                }],
            };
            matcher = proto_matcher::Matcher {
                on_no_match: None,
                matcher_type: Some(m::MatcherType::MatcherTree(m::MatcherTree {
                    input: Some(make_ext(
                        "n",
                        "xuma.core.v1.MapInput",
                        &crate::xuma::core::v1::MapInput::default(),
                    )),
                    tree_type: Some(m::matcher_tree::TreeType::CustomMatch(make_ext(
                        "ranges",
                        "xds.type.matcher.v3.Int64RangeMatcher",
                        &ranges,
                    ))),
                })),
            };
        }
        assert!(matches!(
            convert_matcher(&matcher, &resolver),
            Err(MatcherError::DepthExceeded { .. })
        ));
    }

    #[test]
    fn convert_with_on_no_match() {
        let resolver = test_resolver();

        let input_config = crate::xuma::core::v1::MapInput {
            key: "key".into(),
            ..Default::default()
        };
        let hit_action = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "hit".into(),
        };
        let miss_action = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "miss".into(),
        };

        let proto = proto_matcher::Matcher {
            on_no_match: Some(Box::new(proto_matcher::matcher::OnMatch {
                keep_matching: false,
                on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                    make_ext("fallback", "xuma.core.v1.NamedAction", &miss_action),
                )),
            })),
            matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                proto_matcher::matcher::MatcherList {
                    matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                        predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                            match_type: Some(
                                proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                                    proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                                        input: Some(make_ext("input", "xuma.core.v1.MapInput", &input_config)),
                                        matcher: Some(
                                            proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                                proto_matcher::StringMatcher {
                                                    ignore_case: false,
                                                    match_pattern: Some(
                                                        proto_matcher::string_matcher::MatchPattern::Prefix("admin".into()),
                                                    ),
                                                },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                        on_match: Some(proto_matcher::matcher::OnMatch {
                            keep_matching: false,
                            on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                                make_ext("action", "xuma.core.v1.NamedAction", &hit_action),
                            )),
                        }),
                    }],
                },
            )),
        };

        let config = convert_matcher(&proto, &resolver).unwrap();
        assert!(config.on_no_match.is_some());
        match config.on_no_match.unwrap() {
            OnMatchIr::Action { action } => {
                assert_eq!(action.config["name"], "miss");
            }
            other => panic!("expected Action, got {other:?}"),
        }
    }

    #[test]
    fn convert_and_predicate() {
        let resolver = test_resolver();

        let input1 = crate::xuma::core::v1::MapInput {
            key: "role".into(),
            ..Default::default()
        };
        let input2 = crate::xuma::core::v1::MapInput {
            key: "org".into(),
            ..Default::default()
        };
        let action = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "both".into(),
        };

        let make_single = |input: &crate::xuma::core::v1::MapInput, pattern: &str| {
            proto_matcher::matcher::matcher_list::Predicate {
                match_type: Some(
                    proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                        proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                            input: Some(make_ext("in", "xuma.core.v1.MapInput", input)),
                            matcher: Some(
                                proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                    proto_matcher::StringMatcher {
                                        ignore_case: false,
                                        match_pattern: Some(
                                            proto_matcher::string_matcher::MatchPattern::Exact(pattern.into()),
                                        ),
                                    },
                                ),
                            ),
                        },
                    ),
                ),
            }
        };

        let proto = proto_matcher::Matcher {
            on_no_match: None,
            matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                proto_matcher::matcher::MatcherList {
                    matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                        predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                            match_type: Some(
                                proto_matcher::matcher::matcher_list::predicate::MatchType::AndMatcher(
                                    proto_matcher::matcher::matcher_list::predicate::PredicateList {
                                        predicate: vec![
                                            make_single(&input1, "admin"),
                                            make_single(&input2, "acme"),
                                        ],
                                    },
                                ),
                            ),
                        }),
                        on_match: Some(proto_matcher::matcher::OnMatch {
                            keep_matching: false,
                            on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                                make_ext("act", "xuma.core.v1.NamedAction", &action),
                            )),
                        }),
                    }],
                },
            )),
        };

        let config = convert_matcher(&proto, &resolver).unwrap();
        match &list_of(&config)[0].predicate {
            PredicateIr::And { predicates } => assert_eq!(predicates.len(), 2),
            other => panic!("expected And, got {other:?}"),
        }
    }

    #[test]
    fn convert_missing_matcher_type_errors() {
        let resolver = test_resolver();

        let proto = proto_matcher::Matcher {
            on_no_match: None,
            matcher_type: None,
        };

        let err = convert_matcher(&proto, &resolver).unwrap_err();
        assert!(matches!(err, MatcherError::InvalidConfig { .. }));
    }

    /// NamedAction → String: extracts the `name` field as the action value.
    struct NamedActionFactory;

    impl xuma_core::ActionFactory<String> for NamedActionFactory {
        type Config = crate::xuma::core::v1::NamedAction;

        fn from_config(config: Self::Config) -> Result<String, MatcherError> {
            Ok(config.name)
        }
    }

    fn test_action_registry() -> xuma_core::ActionRegistry<String> {
        xuma_core::ActionRegistryBuilder::new()
            .action::<NamedActionFactory>("xuma.core.v1.NamedAction")
            .build()
    }

    /// `ignoreCase` survives the whole proto path.
    ///
    /// It used to be read from the proto and discarded in
    /// `convert_string_matcher`, under a comment claiming the registry handled
    /// it. The registry never saw it. A config that said `ignoreCase: true`
    /// matched case-sensitively, and nothing reported that.
    ///
    /// The conformance suite cannot express this yet — the terse `config:`
    /// dialect has no `ignore_case` field — so this is where SF1 is pinned
    /// until the fixtures move to protojson.
    #[test]
    fn e2e_ignore_case_survives_the_proto_path() {
        let registry = crate::kv::register(xuma_core::RegistryBuilder::new()).build();
        let actions = test_action_registry();
        let resolver = test_resolver();

        let build = |ignore_case: bool| {
            let input_config = crate::xuma::core::v1::MapInput {
                key: "role".into(),
                ..Default::default()
            };
            let action_config = crate::xuma::core::v1::NamedAction {
                metadata: Default::default(),
                name: "allow".into(),
            };
            let proto = proto_matcher::Matcher {
                on_no_match: None,
                matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                    proto_matcher::matcher::MatcherList {
                        matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                            predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                                match_type: Some(
                                    proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                                        proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                                            input: Some(make_ext(
                                                "input",
                                                "xuma.core.v1.MapInput",
                                                &input_config,
                                            )),
                                            matcher: Some(
                                                proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                                    proto_matcher::StringMatcher {
                                                        ignore_case,
                                                        match_pattern: Some(
                                                            proto_matcher::string_matcher::MatchPattern::Exact(
                                                                "admin".into(),
                                                            ),
                                                        ),
                                                    },
                                                ),
                                            ),
                                        },
                                    ),
                                ),
                            }),
                            on_match: Some(proto_matcher::matcher::OnMatch {
                                keep_matching: false,
                                on_match: Some(
                                    proto_matcher::matcher::on_match::OnMatch::Action(make_ext(
                                        "action",
                                        "xuma.core.v1.NamedAction",
                                        &action_config,
                                    )),
                                ),
                            }),
                        }],
                    },
                )),
            };
            load_proto_matcher::<crate::kv::KvContext, String>(
                &registry, &actions, &resolver, &proto,
            )
            .unwrap()
        };

        let shouting = crate::kv::KvContext::new().with("role", "ADMIN");

        assert_eq!(
            build(true).evaluate(&shouting).into_action(),
            Some("allow".to_string()),
            "ignoreCase: true must match ADMIN"
        );
        assert_eq!(
            build(false).evaluate(&shouting).into_action(),
            None,
            "without the flag it must stay case-sensitive"
        );
    }

    #[test]
    fn e2e_proto_to_evaluate_exact_match() {
        let registry = crate::kv::register(xuma_core::RegistryBuilder::new()).build();
        let actions = test_action_registry();
        let resolver = test_resolver();

        let input_config = crate::xuma::core::v1::MapInput {
            key: "role".into(),
            ..Default::default()
        };
        let action_config = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "allow".into(),
        };

        let proto = proto_matcher::Matcher {
            on_no_match: None,
            matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                proto_matcher::matcher::MatcherList {
                    matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                        predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                            match_type: Some(
                                proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                                    proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                                        input: Some(make_ext("input", "xuma.core.v1.MapInput", &input_config)),
                                        matcher: Some(
                                            proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                                proto_matcher::StringMatcher {
                                                    ignore_case: false,
                                                    match_pattern: Some(
                                                        proto_matcher::string_matcher::MatchPattern::Exact("admin".into()),
                                                    ),
                                                },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                        on_match: Some(proto_matcher::matcher::OnMatch {
                            keep_matching: false,
                            on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                                make_ext("action", "xuma.core.v1.NamedAction", &action_config),
                            )),
                        }),
                    }],
                },
            )),
        };

        let matcher = load_proto_matcher(&registry, &actions, &resolver, &proto).unwrap();

        let ctx = crate::kv::KvContext::new().with("role", "admin");
        assert_eq!(
            matcher.evaluate(&ctx).into_action(),
            Some("allow".to_string())
        );

        let ctx = crate::kv::KvContext::new().with("role", "viewer");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }

    #[test]
    fn e2e_proto_with_on_no_match_fallback() {
        let registry = crate::kv::register(xuma_core::RegistryBuilder::new()).build();
        let actions = test_action_registry();
        let resolver = test_resolver();

        let input_config = crate::xuma::core::v1::MapInput {
            key: "role".into(),
            ..Default::default()
        };
        let hit_action = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "allow".into(),
        };
        let miss_action = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "deny".into(),
        };

        let proto = proto_matcher::Matcher {
            on_no_match: Some(Box::new(proto_matcher::matcher::OnMatch {
                keep_matching: false,
                on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                    make_ext("fallback", "xuma.core.v1.NamedAction", &miss_action),
                )),
            })),
            matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                proto_matcher::matcher::MatcherList {
                    matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                        predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                            match_type: Some(
                                proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                                    proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                                        input: Some(make_ext("input", "xuma.core.v1.MapInput", &input_config)),
                                        matcher: Some(
                                            proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                                proto_matcher::StringMatcher {
                                                    ignore_case: false,
                                                    match_pattern: Some(
                                                        proto_matcher::string_matcher::MatchPattern::Exact("admin".into()),
                                                    ),
                                                },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                        on_match: Some(proto_matcher::matcher::OnMatch {
                            keep_matching: false,
                            on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                                make_ext("action", "xuma.core.v1.NamedAction", &hit_action),
                            )),
                        }),
                    }],
                },
            )),
        };

        let matcher = load_proto_matcher(&registry, &actions, &resolver, &proto).unwrap();

        let ctx = crate::kv::KvContext::new().with("role", "admin");
        assert_eq!(
            matcher.evaluate(&ctx).into_action(),
            Some("allow".to_string())
        );

        let ctx = crate::kv::KvContext::new().with("role", "viewer");
        assert_eq!(
            matcher.evaluate(&ctx).into_action(),
            Some("deny".to_string())
        );
    }

    #[test]
    fn e2e_proto_and_predicate() {
        let registry = crate::kv::register(xuma_core::RegistryBuilder::new()).build();
        let actions = test_action_registry();
        let resolver = test_resolver();

        let input_role = crate::xuma::core::v1::MapInput {
            key: "role".into(),
            ..Default::default()
        };
        let input_org = crate::xuma::core::v1::MapInput {
            key: "org".into(),
            ..Default::default()
        };
        let action = crate::xuma::core::v1::NamedAction {
            metadata: Default::default(),
            name: "admin_acme".into(),
        };

        let make_single = |input: &crate::xuma::core::v1::MapInput, pattern: &str| {
            proto_matcher::matcher::matcher_list::Predicate {
                match_type: Some(
                    proto_matcher::matcher::matcher_list::predicate::MatchType::SinglePredicate(
                        proto_matcher::matcher::matcher_list::predicate::SinglePredicate {
                            input: Some(make_ext("in", "xuma.core.v1.MapInput", input)),
                            matcher: Some(
                                proto_matcher::matcher::matcher_list::predicate::single_predicate::Matcher::ValueMatch(
                                    proto_matcher::StringMatcher {
                                        ignore_case: false,
                                        match_pattern: Some(
                                            proto_matcher::string_matcher::MatchPattern::Exact(pattern.into()),
                                        ),
                                    },
                                ),
                            ),
                        },
                    ),
                ),
            }
        };

        let proto = proto_matcher::Matcher {
            on_no_match: None,
            matcher_type: Some(proto_matcher::matcher::MatcherType::MatcherList(
                proto_matcher::matcher::MatcherList {
                    matchers: vec![proto_matcher::matcher::matcher_list::FieldMatcher {
                        predicate: Some(proto_matcher::matcher::matcher_list::Predicate {
                            match_type: Some(
                                proto_matcher::matcher::matcher_list::predicate::MatchType::AndMatcher(
                                    proto_matcher::matcher::matcher_list::predicate::PredicateList {
                                        predicate: vec![
                                            make_single(&input_role, "admin"),
                                            make_single(&input_org, "acme"),
                                        ],
                                    },
                                ),
                            ),
                        }),
                        on_match: Some(proto_matcher::matcher::OnMatch {
                            keep_matching: false,
                            on_match: Some(proto_matcher::matcher::on_match::OnMatch::Action(
                                make_ext("act", "xuma.core.v1.NamedAction", &action),
                            )),
                        }),
                    }],
                },
            )),
        };

        let matcher = load_proto_matcher(&registry, &actions, &resolver, &proto).unwrap();

        let ctx = crate::kv::KvContext::new()
            .with("role", "admin")
            .with("org", "acme");
        assert_eq!(
            matcher.evaluate(&ctx).into_action(),
            Some("admin_acme".to_string())
        );

        let ctx = crate::kv::KvContext::new()
            .with("role", "admin")
            .with("org", "other");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);

        let ctx = crate::kv::KvContext::new()
            .with("role", "viewer")
            .with("org", "other");
        assert_eq!(matcher.evaluate(&ctx).into_action(), None);
    }
}

#[cfg(test)]
mod keep_matching_tests {
    use super::*;
    use crate::any_resolver::AnyResolverBuilder;
    use crate::protojson::parse_matcher_str;

    fn resolver() -> AnyResolver {
        AnyResolverBuilder::new()
            .register::<crate::xuma::core::v1::MapInput>("xuma.core.v1.MapInput")
            .register::<crate::xuma::core::v1::NamedAction>("xuma.core.v1.NamedAction")
            .build()
    }

    fn doc(keep_matching: &str) -> String {
        format!(
            r#"{{
              "matcherList": {{
                "matchers": [{{
                  "predicate": {{
                    "singlePredicate": {{
                      "input": {{
                        "name": "role",
                        "typedConfig": {{
                          "@type": "type.googleapis.com/xuma.core.v1.MapInput",
                          "key": "role"
                        }}
                      }},
                      "valueMatch": {{ "exact": "admin" }}
                    }}
                  }},
                  "onMatch": {{
                    {keep_matching}
                    "action": {{
                      "name": "allow",
                      "typedConfig": {{
                        "@type": "type.googleapis.com/xuma.core.v1.NamedAction",
                        "name": "allow"
                      }}
                    }}
                  }}
                }}]
              }}
            }}"#
        )
    }

    /// Refused, not ignored. xDS `keep_matching` records the action and keeps
    /// evaluating; this engine returns the first match. Accepting the field
    /// silently would answer a different question than the config asked.
    #[test]
    fn keep_matching_is_refused_rather_than_ignored() {
        let r = resolver();
        let proto = parse_matcher_str(&r, &doc(r#""keepMatching": true,"#)).unwrap();
        let err = convert_matcher(&proto, &r).unwrap_err();
        match err {
            MatcherError::Unsupported { ref source } => {
                assert!(source.contains("keep_matching"), "{source}");
            }
            other => panic!("expected Unsupported, got {other:?}"),
        }
    }

    /// The refusal must be about the flag being *set*, not about the field
    /// existing — an explicit `false` is the same config as omitting it.
    #[test]
    fn keep_matching_false_and_absent_both_load() {
        let r = resolver();
        for variant in ["", r#""keepMatching": false,"#] {
            let proto = parse_matcher_str(&r, &doc(variant)).unwrap();
            assert!(convert_matcher(&proto, &r).is_ok(), "variant {variant:?}");
        }
    }
}
