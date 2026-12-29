//! `InputMatcher` — Domain-agnostic value matching
//!
//! The `InputMatcher` trait matches against type-erased `MatchingData`.
//! It is intentionally **non-generic** — matchers can be shared across
//! different context types. This is a key design insight from Envoy.
//!
//! # Available Matchers
//!
//! - [`ExactMatcher`] — Exact string equality
//! - [`PrefixMatcher`] — String prefix match
//! - [`SuffixMatcher`] — String suffix match
//! - [`ContainsMatcher`] — String contains match
//! - [`BoolMatcher`] — Boolean equality
//! - [`Int64Matcher`] — Integer comparison

use crate::{MatchResult, MatcherError, MatchingData};
use std::fmt::Debug;

/// Matches against type-erased [`MatchingData`].
///
/// This trait is intentionally **non-generic**. `InputMatchers` operate on
/// erased data, which means the same matcher (e.g., `ExactMatcher`) can be
/// used across different context types (HTTP, Claude, test).
///
/// # Thread Safety
///
/// All implementations must be `Send + Sync` to support concurrent evaluation
/// and FFI use cases.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, ExactMatcher};
///
/// let matcher = ExactMatcher::new("hello");
/// assert!(matcher.matches(&MatchingData::String("hello".to_string())).is_match());
/// assert!(!matcher.matches(&MatchingData::String("world".to_string())).is_match());
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not implement `InputMatcher`",
    label = "this type cannot match against MatchingData",
    note = "InputMatcher is domain-agnostic — use built-in matchers (ExactMatcher, PrefixMatcher, StringMatcher, etc.) or implement the `matches(&self, &MatchingData) -> MatchResult` method"
)]
pub trait InputMatcher: Send + Sync + Debug {
    /// Decide whether the given value matches.
    ///
    /// A value of a type this matcher does not read is
    /// [`MatchResult::NoMatch`]. [`MatchResult::Undecided`] says the matcher
    /// could not tell, and stops the evaluation without its fallback (D-072).
    fn matches(&self, value: &MatchingData) -> MatchResult;

    /// Returns the data types this matcher supports.
    ///
    /// Used for config-time validation. Default is `["string"]`.
    fn supported_types(&self) -> &[&'static str] {
        &["string"]
    }

    /// How many regexes this matcher holds, counted against
    /// [`MAX_REGEXES`](crate::MAX_REGEXES) when a config loads.
    fn regexes(&self) -> usize {
        0
    }
}

// Blanket implementation for boxed InputMatchers
#[diagnostic::do_not_recommend]
impl InputMatcher for Box<dyn InputMatcher> {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        (**self).matches(value)
    }

    fn supported_types(&self) -> &[&'static str] {
        (**self).supported_types()
    }

    fn regexes(&self) -> usize {
        (**self).regexes()
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// String Matchers
// ═══════════════════════════════════════════════════════════════════════════════

/// Exact string equality matcher.
///
/// Matches when the input string exactly equals the expected value.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, ExactMatcher};
///
/// let matcher = ExactMatcher::new("hello");
/// assert!(matcher.matches(&"hello".into()).is_match());
/// assert!(!matcher.matches(&"Hello".into()).is_match()); // case-sensitive
/// assert!(!matcher.matches(&"hello ".into()).is_match()); // no trimming
/// ```
#[derive(Debug, Clone)]
pub struct ExactMatcher {
    expected: String,
}

impl ExactMatcher {
    /// Create a new exact matcher with the given expected value.
    pub fn new(expected: impl Into<String>) -> Self {
        Self {
            expected: expected.into(),
        }
    }

    /// Returns the expected value.
    #[must_use]
    pub fn expected(&self) -> &str {
        &self.expected
    }
}

impl InputMatcher for ExactMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        MatchResult::from(value.as_str().is_some_and(|s| s == self.expected))
    }
}

/// Prefix string matcher.
///
/// Matches when the input string starts with the specified prefix.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, PrefixMatcher};
///
/// let matcher = PrefixMatcher::new("/api/");
/// assert!(matcher.matches(&"/api/users".into()).is_match());
/// assert!(matcher.matches(&"/api/".into()).is_match());
/// assert!(!matcher.matches(&"/users".into()).is_match());
/// ```
#[derive(Debug, Clone)]
pub struct PrefixMatcher {
    prefix: String,
}

impl PrefixMatcher {
    /// Create a new prefix matcher.
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }

    /// Returns the prefix being matched.
    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }
}

impl InputMatcher for PrefixMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        MatchResult::from(value.as_str().is_some_and(|s| s.starts_with(&self.prefix)))
    }
}

/// Suffix string matcher.
///
/// Matches when the input string ends with the specified suffix.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, SuffixMatcher};
///
/// let matcher = SuffixMatcher::new(".json");
/// assert!(matcher.matches(&"data.json".into()).is_match());
/// assert!(!matcher.matches(&"data.xml".into()).is_match());
/// ```
#[derive(Debug, Clone)]
pub struct SuffixMatcher {
    suffix: String,
}

impl SuffixMatcher {
    /// Create a new suffix matcher.
    pub fn new(suffix: impl Into<String>) -> Self {
        Self {
            suffix: suffix.into(),
        }
    }

    /// Returns the suffix being matched.
    #[must_use]
    pub fn suffix(&self) -> &str {
        &self.suffix
    }
}

impl InputMatcher for SuffixMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        MatchResult::from(value.as_str().is_some_and(|s| s.ends_with(&self.suffix)))
    }
}

/// Contains string matcher.
///
/// Matches when the input string contains the specified substring.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, ContainsMatcher};
///
/// let matcher = ContainsMatcher::new("error");
/// assert!(matcher.matches(&"connection error".into()).is_match());
/// assert!(matcher.matches(&"error: timeout".into()).is_match());
/// assert!(!matcher.matches(&"success".into()).is_match());
/// ```
#[derive(Debug, Clone)]
pub struct ContainsMatcher {
    substring: String,
}

impl ContainsMatcher {
    /// Create a new contains matcher.
    pub fn new(substring: impl Into<String>) -> Self {
        Self {
            substring: substring.into(),
        }
    }

    /// Returns the substring being searched for.
    #[must_use]
    pub fn substring(&self) -> &str {
        &self.substring
    }
}

impl InputMatcher for ContainsMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        MatchResult::from(value.as_str().is_some_and(|s| s.contains(&self.substring)))
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Boolean Matchers
// ═══════════════════════════════════════════════════════════════════════════════

/// Boolean equality matcher.
///
/// Matches when the input boolean equals the expected value.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, BoolMatcher};
///
/// let matcher = BoolMatcher::new(true);
/// assert!(matcher.matches(&MatchingData::Bool(true)).is_match());
/// assert!(!matcher.matches(&MatchingData::Bool(false)).is_match());
/// ```
#[derive(Debug, Clone)]
pub struct BoolMatcher {
    expected: bool,
}

impl BoolMatcher {
    /// Create a new boolean matcher.
    #[must_use]
    pub fn new(expected: bool) -> Self {
        Self { expected }
    }
}

impl InputMatcher for BoolMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        MatchResult::from(value.as_bool().is_some_and(|b| b == self.expected))
    }

    fn supported_types(&self) -> &[&'static str] {
        &["bool"]
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Integer Matcher
// ═══════════════════════════════════════════════════════════════════════════════

/// Integer comparison: equal, in a range, greater or less.
///
/// A comparison no integer satisfies cannot be built, because a rule that
/// never fires reads like one that does.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, Int64Matcher, MatchingData};
///
/// let some = Int64Matcher::greater_than(0).unwrap();
/// assert!(some.matches(&MatchingData::Int(10)).is_match());
/// assert!(!some.matches(&MatchingData::Int(0)).is_match());
/// assert!(Int64Matcher::range(5, 5).is_err());
/// ```
#[derive(Debug, Clone)]
pub struct Int64Matcher {
    accepted: std::ops::RangeInclusive<i64>,
}

impl Int64Matcher {
    /// Match one value.
    #[must_use]
    pub fn exact(value: i64) -> Self {
        Self {
            accepted: value..=value,
        }
    }

    /// Match `[start, end)`, the bounds of xDS `Int64Range`.
    ///
    /// # Errors
    ///
    /// [`MatcherError::InvalidConfig`] if `end` is not above `start`.
    pub fn range(start: i64, end: i64) -> Result<Self, MatcherError> {
        if start >= end {
            return Err(matches_nothing(&format!("range [{start}, {end})")));
        }
        Ok(Self {
            accepted: start..=end - 1,
        })
    }

    /// Match every value above `bound`.
    ///
    /// # Errors
    ///
    /// [`MatcherError::InvalidConfig`] if `bound` is [`i64::MAX`].
    pub fn greater_than(bound: i64) -> Result<Self, MatcherError> {
        let first = bound
            .checked_add(1)
            .ok_or_else(|| matches_nothing(&format!("greater than {bound}")))?;
        Ok(Self {
            accepted: first..=i64::MAX,
        })
    }

    /// Match every value below `bound`.
    ///
    /// # Errors
    ///
    /// [`MatcherError::InvalidConfig`] if `bound` is [`i64::MIN`].
    pub fn less_than(bound: i64) -> Result<Self, MatcherError> {
        let last = bound
            .checked_sub(1)
            .ok_or_else(|| matches_nothing(&format!("less than {bound}")))?;
        Ok(Self {
            accepted: i64::MIN..=last,
        })
    }
}

fn matches_nothing(comparison: &str) -> MatcherError {
    MatcherError::InvalidConfig {
        source: format!("Int64Matcher: {comparison} contains no number"),
    }
}

impl InputMatcher for Int64Matcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        MatchResult::from(matches!(value, MatchingData::Int(n) if self.accepted.contains(n)))
    }

    fn supported_types(&self) -> &[&'static str] {
        &["int"]
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// StringMatcher (xDS Unified)
// ═══════════════════════════════════════════════════════════════════════════════

/// Unified string matcher matching xDS `StringMatcher` proto.
///
/// Combines all string matching strategies with optional case-insensitivity.
/// This is the xDS-native way to express string matching.
///
/// # Example
///
/// ```
/// use xuma_core::{InputMatcher, MatchingData, StringMatcher};
///
/// // Case-insensitive prefix match
/// let matcher = StringMatcher::prefix("/API/", true);
/// assert!(matcher.matches(&"/api/users".into()).is_match());
/// assert!(matcher.matches(&"/API/users".into()).is_match());
///
/// // Regex match
/// let matcher = StringMatcher::regex(r"^user-\d+$").unwrap();
/// assert!(matcher.matches(&"user-123".into()).is_match());
/// assert!(!matcher.matches(&"user-abc".into()).is_match());
/// ```
#[derive(Debug, Clone)]
pub enum StringMatcher {
    /// Exact string equality.
    Exact { value: String, ignore_case: bool },
    /// String prefix match.
    Prefix { value: String, ignore_case: bool },
    /// String suffix match.
    Suffix { value: String, ignore_case: bool },
    /// Substring contains match.
    Contains { value: String, ignore_case: bool },
    /// Regular expression match (RE2 semantics, linear time).
    Regex(regex::Regex),
}

impl StringMatcher {
    /// Create an exact match.
    #[must_use]
    pub fn exact(value: impl Into<String>, ignore_case: bool) -> Self {
        Self::Exact {
            value: value.into(),
            ignore_case,
        }
    }

    /// Create a prefix match.
    #[must_use]
    pub fn prefix(value: impl Into<String>, ignore_case: bool) -> Self {
        Self::Prefix {
            value: value.into(),
            ignore_case,
        }
    }

    /// Create a suffix match.
    #[must_use]
    pub fn suffix(value: impl Into<String>, ignore_case: bool) -> Self {
        Self::Suffix {
            value: value.into(),
            ignore_case,
        }
    }

    /// Create a contains match.
    ///
    /// When `ignore_case` is true, the pattern is pre-lowercased at construction
    /// to avoid redundant allocation per match call.
    #[must_use]
    pub fn contains(value: impl Into<String>, ignore_case: bool) -> Self {
        let value = value.into();
        Self::Contains {
            value: if ignore_case {
                value.to_ascii_lowercase()
            } else {
                value
            },
            ignore_case,
        }
    }

    /// Create a regex match.
    ///
    /// Uses Rust's `regex` crate which guarantees linear time matching (no `ReDoS`).
    ///
    /// # Errors
    ///
    /// Returns `Err` if the regex pattern is invalid.
    pub fn regex(pattern: &str) -> Result<Self, regex::Error> {
        bounded_regex(pattern).map(Self::Regex)
    }

    /// Create a case-insensitive regex match.
    ///
    /// Prepends `(?i)` to the pattern for case-insensitivity.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the regex pattern is invalid.
    pub fn regex_ignore_case(pattern: &str) -> Result<Self, regex::Error> {
        bounded_regex(&format!("(?i){pattern}")).map(Self::Regex)
    }
}

/// Compile with the per-regex memory limits, so a document's regex memory is
/// its regex count times a known constant (D-054).
fn bounded_regex(pattern: &str) -> Result<regex::Regex, regex::Error> {
    regex::RegexBuilder::new(pattern)
        .size_limit(crate::REGEX_SIZE_LIMIT)
        .dfa_size_limit(crate::REGEX_DFA_SIZE_LIMIT)
        .build()
}

impl InputMatcher for StringMatcher {
    fn matches(&self, value: &MatchingData) -> MatchResult {
        let Some(input) = value.as_str() else {
            return MatchResult::NoMatch;
        };

        MatchResult::from(match self {
            Self::Exact { value, ignore_case } => {
                if *ignore_case {
                    input.eq_ignore_ascii_case(value)
                } else {
                    input == value
                }
            }
            Self::Prefix { value, ignore_case } => {
                if *ignore_case {
                    input
                        .get(..value.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(value))
                } else {
                    input.starts_with(value.as_str())
                }
            }
            Self::Suffix { value, ignore_case } => {
                if *ignore_case {
                    input
                        .len()
                        .checked_sub(value.len())
                        .and_then(|start| input.get(start..))
                        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(value))
                } else {
                    input.ends_with(value.as_str())
                }
            }
            Self::Contains { value, ignore_case } => {
                if *ignore_case {
                    // value is pre-lowercased at construction time
                    input.to_ascii_lowercase().contains(value.as_str())
                } else {
                    input.contains(value.as_str())
                }
            }
            Self::Regex(re) => re.is_match(input),
        })
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// InputMatcherFactory impls (feature = "registry")
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(feature = "registry")]
pub(crate) use into_input_matcher::Int64RangeConfig;

#[cfg(feature = "registry")]
mod into_input_matcher {
    use super::{BoolMatcher, InputMatcher, Int64Matcher, StringMatcher};
    use crate::registry::InputMatcherFactory;
    use crate::MatcherError;
    use serde::{Deserialize, Deserializer};

    // ── BoolMatcher ──────────────────────────────────────────────────────────

    /// Configuration for constructing a [`BoolMatcher`] via the registry.
    #[derive(Debug, Clone, Deserialize)]
    pub struct BoolMatcherConfig {
        /// The boolean value to match against. proto3 omits `false`, so an
        /// absent field is `false`.
        #[serde(default)]
        pub expected: bool,
    }

    impl InputMatcherFactory for BoolMatcher {
        type Config = BoolMatcherConfig;

        fn from_config(config: Self::Config) -> Result<Box<dyn InputMatcher>, MatcherError> {
            Ok(Box::new(BoolMatcher::new(config.expected)))
        }
    }

    // ── Int64Matcher ─────────────────────────────────────────────────────────

    /// Configuration for constructing an [`Int64Matcher`] via the registry.
    /// Exactly one field is set.
    #[derive(Debug, Clone, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Int64MatcherConfig {
        /// `[start, end)`.
        pub range: Option<Int64RangeConfig>,
        /// Equality.
        #[serde(default, deserialize_with = "some_int64")]
        pub exact: Option<i64>,
        /// Strictly above.
        #[serde(default, deserialize_with = "some_int64")]
        pub greater_than: Option<i64>,
        /// Strictly below.
        #[serde(default, deserialize_with = "some_int64")]
        pub less_than: Option<i64>,
    }

    /// xDS `Int64Range`. An omitted bound is 0, as proto3 has it.
    #[derive(Debug, Clone, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Int64RangeConfig {
        /// The first value in the range.
        #[serde(default, deserialize_with = "int64")]
        pub start: i64,
        /// The first value past the range.
        #[serde(default, deserialize_with = "int64")]
        pub end: i64,
    }

    /// protojson writes an int64 as a string and accepts a number.
    fn int64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Int64 {
            Number(i64),
            Text(String),
        }
        match Int64::deserialize(deserializer)? {
            Int64::Number(value) => Ok(value),
            Int64::Text(text) => text.parse().map_err(serde::de::Error::custom),
        }
    }

    fn some_int64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
        int64(deserializer).map(Some)
    }

    impl InputMatcherFactory for Int64Matcher {
        type Config = Int64MatcherConfig;

        fn from_config(config: Self::Config) -> Result<Box<dyn InputMatcher>, MatcherError> {
            let Int64MatcherConfig {
                range,
                exact,
                greater_than,
                less_than,
            } = config;
            Ok(Box::new(match (range, exact, greater_than, less_than) {
                (Some(range), None, None, None) => Int64Matcher::range(range.start, range.end)?,
                (None, Some(value), None, None) => Int64Matcher::exact(value),
                (None, None, Some(bound), None) => Int64Matcher::greater_than(bound)?,
                (None, None, None, Some(bound)) => Int64Matcher::less_than(bound)?,
                _ => {
                    return Err(MatcherError::InvalidConfig {
                        source: "Int64Matcher needs one of range, exact, greaterThan or lessThan"
                            .into(),
                    })
                }
            }))
        }
    }

    // ── StringMatcher ────────────────────────────────────────────────────────

    /// How to match the pattern in a [`StringMatcherConfig`].
    #[derive(Debug, Clone, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum StringMatchType {
        /// Exact string equality.
        Exact,
        /// String prefix match.
        Prefix,
        /// String suffix match.
        Suffix,
        /// Substring contains match.
        Contains,
        /// Regular expression match.
        Regex,
    }

    /// Configuration for constructing a [`StringMatcher`] via the registry.
    ///
    /// JSON example:
    /// ```json
    /// { "value": "/api", "match_type": "prefix", "ignore_case": true }
    /// ```
    #[derive(Debug, Clone, Deserialize)]
    pub struct StringMatcherConfig {
        /// The pattern to match against.
        pub value: String,
        /// How to match the pattern.
        pub match_type: StringMatchType,
        /// Case-insensitive matching (default: false).
        #[serde(default)]
        pub ignore_case: bool,
    }

    impl InputMatcherFactory for StringMatcher {
        type Config = StringMatcherConfig;

        fn from_config(config: Self::Config) -> Result<Box<dyn InputMatcher>, MatcherError> {
            let matcher = match config.match_type {
                StringMatchType::Exact => StringMatcher::exact(config.value, config.ignore_case),
                StringMatchType::Prefix => StringMatcher::prefix(config.value, config.ignore_case),
                StringMatchType::Suffix => StringMatcher::suffix(config.value, config.ignore_case),
                StringMatchType::Contains => {
                    StringMatcher::contains(config.value, config.ignore_case)
                }
                StringMatchType::Regex => if config.ignore_case {
                    StringMatcher::regex_ignore_case(&config.value)
                } else {
                    StringMatcher::regex(&config.value)
                }
                .map_err(|e| MatcherError::InvalidPattern {
                    pattern: config.value.clone(),
                    source: e.to_string(),
                })?,
            };
            Ok(Box::new(matcher))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exact_matcher() {
        let matcher = ExactMatcher::new("hello");
        assert!(matcher.matches(&"hello".into()).is_match());
        assert!(!matcher.matches(&"Hello".into()).is_match());
        assert!(!matcher.matches(&"hello world".into()).is_match());
        assert!(!matcher.matches(&MatchingData::Int(42)).is_match());
    }

    #[test]
    fn test_prefix_matcher() {
        let matcher = PrefixMatcher::new("/api/");
        assert!(matcher.matches(&"/api/users".into()).is_match());
        assert!(matcher.matches(&"/api/".into()).is_match());
        assert!(!matcher.matches(&"/users".into()).is_match());
    }

    #[test]
    fn test_suffix_matcher() {
        let matcher = SuffixMatcher::new(".json");
        assert!(matcher.matches(&"file.json".into()).is_match());
        assert!(matcher.matches(&".json".into()).is_match());
        assert!(!matcher.matches(&"file.xml".into()).is_match());
    }

    #[test]
    fn test_contains_matcher() {
        let matcher = ContainsMatcher::new("error");
        assert!(matcher.matches(&"an error occurred".into()).is_match());
        assert!(matcher.matches(&"error".into()).is_match());
        assert!(!matcher.matches(&"success".into()).is_match());
    }

    #[test]
    fn test_bool_matcher() {
        let matcher = BoolMatcher::new(true);
        assert!(matcher.matches(&MatchingData::Bool(true)).is_match());
        assert!(!matcher.matches(&MatchingData::Bool(false)).is_match());
        assert!(!matcher
            .matches(&MatchingData::String("true".into()))
            .is_match());
    }

    #[test]
    fn an_integer_bound_at_the_edge_of_i64_is_exact_or_refused() {
        let hit = |m: &Int64Matcher, n| m.matches(&MatchingData::Int(n)).is_match();

        let above = Int64Matcher::greater_than(i64::MAX - 1).unwrap();
        assert!(hit(&above, i64::MAX) && !hit(&above, i64::MAX - 1));
        let below = Int64Matcher::less_than(i64::MIN + 1).unwrap();
        assert!(hit(&below, i64::MIN) && !hit(&below, i64::MIN + 1));

        assert!(Int64Matcher::greater_than(i64::MAX).is_err());
        assert!(Int64Matcher::less_than(i64::MIN).is_err());
        assert!(Int64Matcher::range(2, 1).is_err());
        assert!(!above.matches(&"9223372036854775807".into()).is_match());
    }

    #[test]
    fn test_string_matcher_exact() {
        let m = StringMatcher::exact("hello", false);
        assert!(m.matches(&"hello".into()).is_match());
        assert!(!m.matches(&"Hello".into()).is_match());

        let m = StringMatcher::exact("hello", true);
        assert!(m.matches(&"hello".into()).is_match());
        assert!(m.matches(&"HELLO".into()).is_match());
    }

    #[test]
    fn test_string_matcher_prefix() {
        let m = StringMatcher::prefix("/api/", false);
        assert!(m.matches(&"/api/users".into()).is_match());
        assert!(!m.matches(&"/API/users".into()).is_match());

        let m = StringMatcher::prefix("/api/", true);
        assert!(m.matches(&"/API/users".into()).is_match());
    }

    #[test]
    fn test_string_matcher_suffix() {
        let m = StringMatcher::suffix(".JSON", true);
        assert!(m.matches(&"file.json".into()).is_match());
        assert!(m.matches(&"file.JSON".into()).is_match());
    }

    #[test]
    fn test_string_matcher_contains() {
        let m = StringMatcher::contains("error", true);
        assert!(m.matches(&"an ERROR occurred".into()).is_match());
    }

    #[test]
    fn test_string_matcher_regex() {
        let m = StringMatcher::regex(r"^user-\d+$").unwrap();
        assert!(m.matches(&"user-123".into()).is_match());
        assert!(!m.matches(&"user-abc".into()).is_match());
        assert!(!m.matches(&"USER-123".into()).is_match());

        let m = StringMatcher::regex_ignore_case(r"^user-\d+$").unwrap();
        assert!(m.matches(&"USER-123".into()).is_match());
    }

    #[test]
    fn a_regex_whose_program_exceeds_the_size_limit_is_refused() {
        let err = StringMatcher::regex("(?:[a-z]{1000}){1000}").unwrap_err();
        assert!(err.to_string().contains("size limit"), "{err}");
    }
}
