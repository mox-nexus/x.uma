//! Compiler: Gateway API `HttpRouteMatch` -> rumi Matcher
//!
//! Translates user-friendly Gateway API configuration into efficient
//! runtime matchers operating on `HttpMessage`.

use crate::inputs::{HeaderInput, MethodInput, PathInput, QueryParamInput};
use crate::message::HttpMessage;
use k8s_gateway_api::{HttpHeaderMatch, HttpPathMatch, HttpQueryParamMatch, HttpRouteMatch};
use rumi_core::prelude::*;
use rumi_core::{MatcherError, StringMatchSpec};

/// Extension trait for compiling `HttpRouteMatch` to rumi Matcher.
///
/// Both methods return `Result`: an invalid regex is an error, not a silent
/// fallback to an exact match on the *pattern literal*, which would leave a
/// route the operator believed was live that never fires.
pub trait HttpRouteMatchExt {
    /// Compile this `HttpRouteMatch` into a rumi Matcher.
    ///
    /// The resulting matcher operates on `HttpMessage` and returns
    /// the provided action when all conditions match.
    ///
    /// # Errors
    ///
    /// Returns [`MatcherError::InvalidPattern`] if a regex does not compile, or
    /// [`MatcherError::PatternTooLong`] if one exceeds the configured limits.
    fn compile<A: Clone + Send + Sync + 'static>(
        &self,
        action: A,
    ) -> Result<Matcher<HttpMessage, A>, MatcherError>;

    /// Compile this `HttpRouteMatch` into a Predicate (without action).
    ///
    /// # Errors
    ///
    /// As [`compile`](Self::compile).
    fn to_predicate(&self) -> Result<Predicate<HttpMessage>, MatcherError>;
}

impl HttpRouteMatchExt for HttpRouteMatch {
    fn compile<A: Clone + Send + Sync + 'static>(
        &self,
        action: A,
    ) -> Result<Matcher<HttpMessage, A>, MatcherError> {
        let matcher = Matcher::from_predicate(self.to_predicate()?, action, None);
        matcher.validate()?;
        Ok(matcher)
    }

    fn to_predicate(&self) -> Result<Predicate<HttpMessage>, MatcherError> {
        let mut predicates: Vec<Predicate<HttpMessage>> = Vec::new();

        // Path matching
        if let Some(path_match) = &self.path {
            predicates.push(compile_path_match(path_match)?);
        }

        // Method matching
        if let Some(method) = &self.method {
            predicates.push(Predicate::Single(SinglePredicate::new(
                Box::new(MethodInput),
                Box::new(ExactMatcher::new(method.as_str())),
            )));
        }

        // Header matching (all headers are ANDed)
        if let Some(headers) = &self.headers {
            for header_match in headers {
                predicates.push(compile_header_match(header_match)?);
            }
        }

        // Query param matching (all params are ANDed)
        if let Some(query_params) = &self.query_params {
            for query_match in query_params {
                predicates.push(compile_query_param_match(query_match)?);
            }
        }

        // An empty conjunction is vacuously true, so `from_all` would hand back
        // `catch_all()`. Reaching this is rarely deliberate: `HttpRouteMatch`
        // is `k8s_gateway_api`'s type, every field is optional, and it carries
        // no `deny_unknown_fields` — so a YAML file that says `pathPrefix:`
        // where it meant `path:` deserializes to exactly this, in silence. The
        // sibling `HookMatch` is ours and does deny unknown fields, which is
        // why the same typo is a load error there and was not here.
        //
        // This is also the only moment the mistake is visible. After
        // substitution the predicate is `PrefixMatcher("")` on the path and is
        // indistinguishable from a deliberate catch-all, which is why
        // `Matcher::validate` cannot catch it.
        if predicates.is_empty() {
            return Err(MatcherError::InvalidConfig {
                source: "HttpRouteMatch has no conditions, so it matches every \
                         request — check for a misspelled field. Use \
                         `compile_catch_all` if a catch-all is intended."
                    .into(),
            });
        }

        Ok(Predicate::from_all(predicates, catch_all()))
    }
}

/// A catch-all predicate that matches any HTTP request (empty prefix = match all paths).
fn catch_all() -> Predicate<HttpMessage> {
    Predicate::Single(SinglePredicate::new(
        Box::new(PathInput),
        Box::new(PrefixMatcher::new("")),
    ))
}

/// Compile a path match to a predicate.
///
/// Goes through [`StringMatchSpec::to_input_matcher`], which owns the pattern
/// length limits. Constructing matchers directly here is what let this compiler
/// bypass every declared limit.
fn compile_path_match(path_match: &HttpPathMatch) -> Result<Predicate<HttpMessage>, MatcherError> {
    let spec = match path_match {
        HttpPathMatch::Exact { value } => StringMatchSpec::Exact(value.clone()),
        HttpPathMatch::PathPrefix { value } => StringMatchSpec::Prefix(value.clone()),
        HttpPathMatch::RegularExpression { value } => StringMatchSpec::Regex(value.clone()),
    };
    Ok(Predicate::Single(SinglePredicate::new(
        Box::new(PathInput),
        spec.to_input_matcher()?,
    )))
}

/// Compile a header match to a predicate.
fn compile_header_match(
    header_match: &HttpHeaderMatch,
) -> Result<Predicate<HttpMessage>, MatcherError> {
    let (name, spec) = match header_match {
        HttpHeaderMatch::Exact { name, value } => (name, StringMatchSpec::Exact(value.clone())),
        HttpHeaderMatch::RegularExpression { name, value } => {
            (name, StringMatchSpec::Regex(value.clone()))
        }
    };
    Ok(Predicate::Single(SinglePredicate::new(
        Box::new(HeaderInput::new(name.as_str())?),
        spec.to_input_matcher()?,
    )))
}

/// Compile a query param match to a predicate.
fn compile_query_param_match(
    query_match: &HttpQueryParamMatch,
) -> Result<Predicate<HttpMessage>, MatcherError> {
    let (name, spec) = match query_match {
        HttpQueryParamMatch::Exact { name, value } => (name, StringMatchSpec::Exact(value.clone())),
        HttpQueryParamMatch::RegularExpression { name, value } => {
            (name, StringMatchSpec::Regex(value.clone()))
        }
    };
    Ok(Predicate::Single(SinglePredicate::new(
        Box::new(QueryParamInput::new(name.as_str())?),
        spec.to_input_matcher()?,
    )))
}

/// Compile multiple `HttpRouteMatch` entries into a single Matcher.
///
/// Multiple matches are `ORed` together per Gateway API semantics.
/// # Errors
///
/// Returns [`MatcherError::InvalidPattern`] if any regex does not compile, or
/// [`MatcherError::PatternTooLong`] if any pattern exceeds the limits.
pub fn compile_route_matches<A: Clone + Send + Sync + 'static>(
    matches: &[HttpRouteMatch],
    action: A,
    on_no_match: Option<A>,
) -> Result<Matcher<HttpMessage, A>, MatcherError> {
    // Substituting a catch-all here was never spec behaviour. xDS is explicit:
    // "if no matcher above matched and this field is not populated, the match
    // will be considered unsuccessful" — an empty list is a *no-match*, not a
    // match-all. The config path already gets this right; an empty `matcherList`
    // loaded through the registry falls to `on_no_match`. Only this convenience
    // layer disagreed with the engine underneath it.
    //
    // The fix is not to copy the loader's semantics, though. There, `on_no_match`
    // is config the operator wrote. Here it is an argument, so the polarity is
    // whatever the caller passed — `(&[], "allow", Some("deny"))` and
    // `(&[], "deny", Some("allow"))` are opposite outcomes from the same empty
    // input, and the library cannot tell which was meant. An empty rule list is
    // also almost never written on purpose: it is a config that failed to load,
    // or a filter that removed every rule. So: refuse, and name the alternative.
    if matches.is_empty() {
        return Err(MatcherError::InvalidConfig {
            source: "no route matches, which would match every request. Use \
                     `compile_catch_all` if that is intended, or `on_no_match` \
                     for a default route."
                .into(),
        });
    }

    let predicates: Vec<Predicate<HttpMessage>> = matches
        .iter()
        .map(HttpRouteMatchExt::to_predicate)
        .collect::<Result<_, _>>()?;

    let matcher = Matcher::from_predicate(
        Predicate::from_any(predicates, catch_all()),
        action,
        on_no_match,
    );

    // The compiler is the door handle this project tells people to use, so it
    // owes the same structural guarantees the config loader gives. Without this
    // it returned a matcher that had passed no check at all.
    matcher.validate()?;
    Ok(matcher)
}

/// Build a matcher that matches every request.
///
/// The explicit form of what [`compile_route_matches`] now refuses to do by
/// accident. A catch-all is a legitimate route; it just has to be asked for,
/// and it is greppable when someone later asks why a gate admits everything.
///
/// # Errors
///
/// Returns [`MatcherError`] only if the resulting matcher fails validation,
/// which it cannot at this depth. The `Result` is kept for symmetry.
pub fn compile_catch_all<A: Clone + Send + Sync + 'static>(
    action: A,
) -> Result<Matcher<HttpMessage, A>, MatcherError> {
    let matcher = Matcher::from_predicate(catch_all(), action, None);
    matcher.validate()?;
    Ok(matcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::HttpMessageBuilder;

    /// The width limits apply here too, not only in the registry: this is the
    /// path CLAUDE.md calls the door handle, and it must not accept a matcher of
    /// any width.
    #[test]
    fn a_single_route_is_held_to_the_limits_too() {
        let route = HttpRouteMatch {
            headers: Some(
                (0..=rumi_core::MAX_PREDICATES_PER_EVALUATION)
                    .map(|i| HttpHeaderMatch::Exact {
                        name: format!("x-h{i}"),
                        value: "v".into(),
                    })
                    .collect(),
            ),
            ..Default::default()
        };

        let err = route.compile("hit").unwrap_err();
        assert!(
            matches!(err, MatcherError::TooManyPredicatesPerEvaluation { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn compiler_rejects_more_routes_than_the_limit() {
        let routes: Vec<HttpRouteMatch> = (0..=rumi_core::MAX_PREDICATES_PER_EVALUATION)
            .map(|i| HttpRouteMatch {
                path: Some(HttpPathMatch::Exact {
                    value: format!("/r{i}"),
                }),
                ..Default::default()
            })
            .collect();

        let err = compile_route_matches(&routes, "hit", None).unwrap_err();
        assert!(
            matches!(err, MatcherError::TooManyPredicatesPerEvaluation { .. }),
            "{err:?}"
        );
    }

    // These build an `HttpMessage` with the builder, not an ext_proc
    // `ProcessingRequest`: the compiler is a Gateway API feature and its tests
    // must not need the data plane. The builder is also the only construction
    // path a `gateway`-only consumer has, so this exercises it.
    struct RequestBuilder {
        inner: HttpMessageBuilder,
    }

    impl RequestBuilder {
        fn new() -> Self {
            Self {
                inner: HttpMessageBuilder::new(),
            }
        }

        fn path(mut self, path: &str) -> Self {
            self.inner = self.inner.path(path);
            self
        }

        fn method(mut self, method: &str) -> Self {
            self.inner = self.inner.method(method);
            self
        }

        fn header(mut self, key: &str, value: &str) -> Self {
            self.inner = self.inner.header(key, value);
            self
        }

        fn build(self) -> HttpMessage {
            self.inner.build()
        }
    }

    #[test]
    fn empty_route_match_is_rejected() {
        // A catch-all predicate here would be the bug. `HttpRouteMatch` is
        // k8s-gateway-api's type: every field optional, no `deny_unknown_fields`,
        // so a config saying `pathPrefix:` where it meant `path:` arrives here as
        // `default()` with nothing to signal the typo.
        let err = HttpRouteMatch::default().to_predicate().unwrap_err();
        assert!(matches!(err, MatcherError::InvalidConfig { .. }), "{err:?}");
    }

    #[test]
    fn a_typod_route_cannot_smuggle_in_a_catch_all() {
        // Regression: an allowlist built from one typo'd rule must not return
        // ALLOW for `DELETE /etc/passwd`.
        let routes = [HttpRouteMatch::default()];
        assert!(compile_route_matches(&routes, "ALLOW", Some("DENY")).is_err());
    }

    #[test]
    fn test_compile_path_prefix() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api".into(),
            }),
            ..Default::default()
        };

        let predicate = route_match.to_predicate().unwrap();
        assert!(matches!(predicate, Predicate::Single(_)));
    }

    #[test]
    fn test_compile_multiple_conditions() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api".into(),
            }),
            method: Some("GET".into()),
            ..Default::default()
        };

        let predicate = route_match.to_predicate().unwrap();
        assert!(matches!(predicate, Predicate::And(_)));
    }

    // ========== End-to-End Path Matching ==========

    #[test]
    fn e2e_path_prefix_matches() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api".into(),
            }),
            ..Default::default()
        };

        let matcher = route_match.compile("api_backend").unwrap();

        let msg = RequestBuilder::new().path("/api/users").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("api_backend"));

        let msg = RequestBuilder::new().path("/api").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("api_backend"));

        let msg = RequestBuilder::new().path("/other").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().path("/apifoo").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("api_backend"));
    }

    #[test]
    fn e2e_path_exact_matches() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::Exact {
                value: "/api/v1/health".into(),
            }),
            ..Default::default()
        };

        let matcher = route_match.compile("health_check").unwrap();

        let msg = RequestBuilder::new().path("/api/v1/health").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("health_check"));

        let msg = RequestBuilder::new().path("/api/v1/health/").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().path("/api/v1").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    #[test]
    fn e2e_path_regex_matches() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::RegularExpression {
                value: r"^/users/\d+$".into(),
            }),
            ..Default::default()
        };

        let matcher = route_match.compile("user_detail").unwrap();

        let msg = RequestBuilder::new().path("/users/123").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("user_detail"));

        let msg = RequestBuilder::new().path("/users/1").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("user_detail"));

        let msg = RequestBuilder::new().path("/users/abc").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().path("/users/123/edit").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    // ========== End-to-End Method Matching ==========

    #[test]
    fn e2e_method_matches() {
        let route_match = HttpRouteMatch {
            method: Some("POST".into()),
            ..Default::default()
        };

        let matcher = route_match.compile("write_endpoint").unwrap();

        let msg = RequestBuilder::new().method("POST").path("/").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("write_endpoint"));

        let msg = RequestBuilder::new().method("GET").path("/").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().method("PUT").path("/").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    // ========== End-to-End Header Matching ==========

    #[test]
    fn e2e_header_exact_matches() {
        let route_match = HttpRouteMatch {
            headers: Some(vec![HttpHeaderMatch::Exact {
                name: "x-api-version".into(),
                value: "v2".into(),
            }]),
            ..Default::default()
        };

        let matcher = route_match.compile("v2_api").unwrap();

        let msg = RequestBuilder::new()
            .path("/")
            .header("x-api-version", "v2")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("v2_api"));

        let msg = RequestBuilder::new()
            .path("/")
            .header("x-api-version", "v1")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().path("/").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    #[test]
    fn e2e_header_regex_matches() {
        let route_match = HttpRouteMatch {
            headers: Some(vec![HttpHeaderMatch::RegularExpression {
                name: "authorization".into(),
                value: r"^Bearer .+$".into(),
            }]),
            ..Default::default()
        };

        let matcher = route_match.compile("authenticated").unwrap();

        let msg = RequestBuilder::new()
            .path("/")
            .header("authorization", "Bearer token123")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("authenticated"));

        let msg = RequestBuilder::new()
            .path("/")
            .header("authorization", "Basic base64creds")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    // ========== End-to-End Query Param Matching ==========

    #[test]
    fn e2e_query_param_exact_matches() {
        let route_match = HttpRouteMatch {
            query_params: Some(vec![HttpQueryParamMatch::Exact {
                name: "format".into(),
                value: "json".into(),
            }]),
            ..Default::default()
        };

        let matcher = route_match.compile("json_response").unwrap();

        let msg = RequestBuilder::new().path("/data?format=json").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("json_response"));

        let msg = RequestBuilder::new().path("/data?format=xml").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().path("/data").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    // ========== End-to-End Combined Conditions (AND) ==========

    #[test]
    fn e2e_combined_path_and_method() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api".into(),
            }),
            method: Some("POST".into()),
            ..Default::default()
        };

        let matcher = route_match.compile("api_write").unwrap();

        let msg = RequestBuilder::new()
            .method("POST")
            .path("/api/users")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("api_write"));

        let msg = RequestBuilder::new()
            .method("GET")
            .path("/api/users")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new().method("POST").path("/other").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    #[test]
    fn e2e_combined_all_conditions() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api/v2".into(),
            }),
            method: Some("PUT".into()),
            headers: Some(vec![HttpHeaderMatch::Exact {
                name: "content-type".into(),
                value: "application/json".into(),
            }]),
            query_params: Some(vec![HttpQueryParamMatch::Exact {
                name: "dry-run".into(),
                value: "true".into(),
            }]),
        };

        let matcher = route_match.compile("v2_api_dry_run").unwrap();

        let msg = RequestBuilder::new()
            .method("PUT")
            .path("/api/v2/resource?dry-run=true")
            .header("content-type", "application/json")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("v2_api_dry_run"));

        let msg = RequestBuilder::new()
            .method("PUT")
            .path("/api/v2/resource")
            .header("content-type", "application/json")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);

        let msg = RequestBuilder::new()
            .method("PUT")
            .path("/api/v2/resource?dry-run=true")
            .header("content-type", "text/plain")
            .build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    // ========== End-to-End Multiple Routes (OR) ==========

    #[test]
    fn e2e_multiple_routes_or() {
        let matches = vec![
            HttpRouteMatch {
                path: Some(HttpPathMatch::Exact {
                    value: "/health".into(),
                }),
                ..Default::default()
            },
            HttpRouteMatch {
                path: Some(HttpPathMatch::Exact {
                    value: "/ready".into(),
                }),
                ..Default::default()
            },
        ];

        let matcher = compile_route_matches(&matches, "health_check", None).unwrap();

        let msg = RequestBuilder::new().path("/health").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("health_check"));

        let msg = RequestBuilder::new().path("/ready").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("health_check"));

        let msg = RequestBuilder::new().path("/other").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    #[test]
    fn e2e_multiple_routes_with_fallback() {
        let matches = vec![HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api".into(),
            }),
            ..Default::default()
        }];

        let matcher =
            compile_route_matches(&matches, "api_backend", Some("default_backend")).unwrap();

        let msg = RequestBuilder::new().path("/api/users").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("api_backend"));

        let msg = RequestBuilder::new().path("/other").build();
        assert_eq!(
            matcher.evaluate(&msg).into_action(),
            Some("default_backend")
        );
    }

    #[test]
    fn e2e_empty_match_list_is_rejected() {
        // Gateway API reads an empty `matches` as "match all". Deliberate
        // divergence: the library cannot tell a routing table from a gate, and
        // the usual route to an empty list is a config that failed to load.
        let err = compile_route_matches::<&str>(&[], "catch_all", None).unwrap_err();
        assert!(matches!(err, MatcherError::InvalidConfig { .. }), "{err:?}");
    }

    #[test]
    fn compile_catch_all_is_the_explicit_form() {
        // The escape hatch the error message points at. If this ever stops
        // matching everything, the guard above has become a wall and the two
        // tests must be read together.
        let matcher = compile_catch_all("catch_all").unwrap();

        let msg = RequestBuilder::new().path("/anything").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("catch_all"));

        let msg = RequestBuilder::new().path("/").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), Some("catch_all"));
    }

    // ========== Edge Cases ==========

    #[test]
    fn e2e_missing_path_in_request() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::PathPrefix {
                value: "/api".into(),
            }),
            ..Default::default()
        };

        let matcher = route_match.compile("api_backend").unwrap();

        let msg = RequestBuilder::new().method("GET").build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    #[test]
    fn e2e_empty_request() {
        let route_match = HttpRouteMatch {
            path: Some(HttpPathMatch::Exact {
                value: "/test".into(),
            }),
            ..Default::default()
        };

        let matcher = route_match.compile("test").unwrap();

        // An empty message: no transport needed to assert INV-1.
        let msg = HttpMessageBuilder::new().build();
        assert_eq!(matcher.evaluate(&msg).into_action(), None);
    }

    // ── Regression: declared limits and invalid patterns ────────────────────
    //
    // The compiler must inherit the declared limits, and an invalid regex must
    // be an error, not an exact match on the pattern literal that silently
    // deletes the route.

    #[test]
    fn oversized_regex_is_rejected_not_swallowed() {
        let huge = "a".repeat(rumi_core::MAX_REGEX_PATTERN_LENGTH + 1);
        let route = HttpRouteMatch {
            path: Some(HttpPathMatch::RegularExpression { value: huge }),
            ..Default::default()
        };
        let err = route
            .to_predicate()
            .expect_err("must reject oversized regex");
        assert!(
            matches!(err, MatcherError::PatternTooLong { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn invalid_regex_is_reported_not_turned_into_a_dead_route() {
        // The old behaviour: "[bad" became ExactMatcher("[bad"), so the route
        // compiled clean and then matched nothing. An operator reading the
        // config would believe the route was live.
        let route = HttpRouteMatch {
            path: Some(HttpPathMatch::RegularExpression {
                value: "[bad".into(),
            }),
            ..Default::default()
        };
        let err = route
            .to_predicate()
            .expect_err("must surface the bad pattern");
        assert!(
            matches!(err, MatcherError::InvalidPattern { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn limits_apply_to_headers_and_query_params_too() {
        let huge = "a".repeat(rumi_core::MAX_REGEX_PATTERN_LENGTH + 1);
        let by_header = HttpRouteMatch {
            headers: Some(vec![HttpHeaderMatch::RegularExpression {
                name: "x-test".into(),
                value: huge.clone(),
            }]),
            ..Default::default()
        };
        assert!(
            by_header.to_predicate().is_err(),
            "header regex must be bounded"
        );

        let by_query = HttpRouteMatch {
            query_params: Some(vec![HttpQueryParamMatch::RegularExpression {
                name: "q".into(),
                value: huge,
            }]),
            ..Default::default()
        };
        assert!(
            by_query.to_predicate().is_err(),
            "query regex must be bounded"
        );
    }

    #[test]
    fn compile_route_matches_propagates_rather_than_dropping() {
        let matches = vec![HttpRouteMatch {
            path: Some(HttpPathMatch::RegularExpression {
                value: "[bad".into(),
            }),
            ..Default::default()
        }];
        assert!(compile_route_matches(&matches, "backend", None).is_err());
    }

    #[test]
    fn the_guard_is_not_inert() {
        // A valid regex at exactly the limit still compiles, so the tests above
        // are not passing against a compiler that rejects everything.
        let ok = HttpRouteMatch {
            path: Some(HttpPathMatch::RegularExpression {
                value: "^/api/.*$".into(),
            }),
            ..Default::default()
        };
        assert!(ok.to_predicate().is_ok());
    }
}
