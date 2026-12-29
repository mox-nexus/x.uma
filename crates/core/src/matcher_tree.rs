//! `MatcherTree` — one lookup in place of a list of predicates.
//!
//! Implements the xDS `MatcherTree` semantics: extract a key via `DataInput`,
//! then look it up in an exact map (hash), a prefix map (radix tree) or a
//! [`TreeLookup`] an extension supplies.
//!
//! # No fallback lives here
//!
//! The proto `MatcherTree` has exactly two members, `input` and the `tree_type`
//! oneof. `on_no_match` belongs to the enclosing `Matcher`; a second one here
//! would put two fallbacks on one condition with no stated precedence. See
//! `DECISIONS.md` D-044.

use crate::{radix_tree::RadixTree, DataInput, MatcherError, MatchingData, OnMatch, TreeLookup};
use std::collections::HashMap;
use std::fmt::Debug;

/// Tree-based matcher using map lookups instead of predicate evaluation.
///
/// This is the xDS `MatcherTree` pattern: extract a key from the context, then
/// look it up in a map. Cheaper than a linear predicate scan when routing on a
/// single key, and the only way to express longest-prefix-wins — a
/// `MatcherList` is first-match-wins in written order, so it returns `/api` for
/// `/api/v2` whenever `/api` is listed first.
///
/// # Variants
///
/// - `ExactMatch` — O(1) hash map lookup
/// - `PrefixMatch` — O(k) radix tree lookup, longest prefix first; a nested miss
///   tries the next shorter prefix (D-055)
/// - `Custom` — whatever a [`TreeLookup`] selects (D-079)
pub enum MatcherTree<Ctx, A: Clone + Send + Sync + 'static> {
    /// O(1) exact string lookup.
    ExactMatch {
        /// Extracts the lookup key from context.
        input: Box<dyn DataInput<Ctx>>,
        /// Whether an absent key leaves the tree undecided (D-069).
        required: bool,
        /// Map from exact key to outcome.
        map: HashMap<String, OnMatch<Ctx, A>>,
    },

    /// O(k) prefix lookup, longest matching prefix first.
    PrefixMatch {
        /// Extracts the lookup key from context.
        input: Box<dyn DataInput<Ctx>>,
        /// Whether an absent key leaves the tree undecided (D-069).
        required: bool,
        /// Radix tree mapping prefixes to outcomes.
        tree: RadixTree<OnMatch<Ctx, A>>,
    },

    /// Lookup by an extension, xDS `custom_match`.
    Custom {
        /// Extracts the value to look up from context.
        input: Box<dyn DataInput<Ctx>>,
        /// Whether an absent value leaves the tree undecided (D-069).
        required: bool,
        /// Picks entries by position.
        lookup: Box<dyn TreeLookup>,
        /// The outcomes, each with the label a trace shows for it.
        entries: Vec<(String, OnMatch<Ctx, A>)>,
    },
}

impl<Ctx, A: Clone + Send + Sync + 'static> MatcherTree<Ctx, A> {
    /// Create an exact-match tree. O(1) hash lookup; keys must match exactly.
    ///
    /// # Errors
    ///
    /// [`MatcherError::DuplicateTreeKey`] if two entries share a key, and
    /// [`MatcherError::IncompatibleTypes`] if the input cannot produce a
    /// string — a tree keyed on an `Int` input can never match anything, so it
    /// is rejected here rather than silently never firing.
    pub fn exact<K, I>(input: Box<dyn DataInput<Ctx>>, entries: I) -> Result<Self, MatcherError>
    where
        K: Into<String>,
        I: IntoIterator<Item = (K, OnMatch<Ctx, A>)>,
    {
        Self::require_type(input.as_ref(), &["string"])?;

        let mut map = HashMap::new();
        for (key, on_match) in entries {
            let key = key.into();
            if map.insert(key.clone(), on_match).is_some() {
                return Err(MatcherError::DuplicateTreeKey { key });
            }
        }

        Ok(Self::ExactMatch {
            input,
            required: false,
            map,
        })
    }

    /// Create a prefix-match tree. O(k) radix lookup, longest prefix first.
    ///
    /// # Errors
    ///
    /// As [`exact`](Self::exact).
    pub fn prefix<K, I>(input: Box<dyn DataInput<Ctx>>, entries: I) -> Result<Self, MatcherError>
    where
        K: Into<String>,
        I: IntoIterator<Item = (K, OnMatch<Ctx, A>)>,
    {
        Self::require_type(input.as_ref(), &["string"])?;

        let mut tree = RadixTree::new();
        for (key, on_match) in entries {
            let key = key.into();
            // `insert` returns the displaced value; discarding it would drop the
            // first rule for a duplicated prefix silently.
            if tree.insert(&key, on_match).is_some() {
                return Err(MatcherError::DuplicateTreeKey { key });
            }
        }

        Ok(Self::PrefixMatch {
            input,
            required: false,
            tree,
        })
    }

    /// Create a tree whose entries `lookup` picks by position. Each entry
    /// carries the label a trace shows for it.
    ///
    /// # Errors
    ///
    /// [`MatcherError::IncompatibleTypes`] if the lookup cannot read what the
    /// input produces.
    pub fn custom(
        input: Box<dyn DataInput<Ctx>>,
        lookup: Box<dyn TreeLookup>,
        entries: Vec<(String, OnMatch<Ctx, A>)>,
    ) -> Result<Self, MatcherError> {
        Self::require_type(input.as_ref(), lookup.supported_types())?;
        Ok(Self::Custom {
            input,
            required: false,
            lookup,
            entries,
        })
    }

    /// Mark the key as required: absent, the tree is undecided and its
    /// matcher's `on_no_match` does not fire (D-069).
    #[must_use]
    pub fn with_required_input(mut self, required: bool) -> Self {
        match &mut self {
            Self::ExactMatch { required: r, .. }
            | Self::PrefixMatch { required: r, .. }
            | Self::Custom { required: r, .. } => {
                *r = required;
            }
        }
        self
    }

    fn input_required(&self) -> bool {
        match self {
            Self::ExactMatch { required, .. }
            | Self::PrefixMatch { required, .. }
            | Self::Custom { required, .. } => *required,
        }
    }

    /// An input the lookup cannot read would never match.
    fn require_type(
        input: &dyn DataInput<Ctx>,
        supported: &[&'static str],
    ) -> Result<(), MatcherError> {
        if supported.contains(&input.data_type()) {
            return Ok(());
        }
        Err(MatcherError::IncompatibleTypes {
            input_type: input.data_type().to_string(),
            matcher_types: supported.iter().map(ToString::to_string).collect(),
        })
    }

    /// The value to look up for this context. A map is keyed by strings, so
    /// for one anything else is absent.
    pub(crate) fn key(&self, ctx: &Ctx) -> Option<MatchingData> {
        match self {
            Self::ExactMatch { input, .. } | Self::PrefixMatch { input, .. } => {
                input.get(ctx).filter(|value| value.as_str().is_some())
            }
            Self::Custom { input, .. } => input.get(ctx),
        }
    }

    /// The entries a key selects, in the order they are tried, each with the
    /// key that won it, or for a custom tree its label.
    ///
    /// An exact map yields at most one. A prefix tree yields every matching
    /// prefix, longest first, because a nested matcher that produces nothing
    /// hands the lookup to the next shorter prefix (D-055). Split out from
    /// [`evaluate`](Self::evaluate) so the traced path reuses the same
    /// decision rather than reimplementing it.
    pub(crate) fn candidates<'a>(
        &'a self,
        key: &'a MatchingData,
    ) -> Vec<(&'a str, &'a OnMatch<Ctx, A>)> {
        let text = key.as_str().unwrap_or_default();
        match self {
            Self::ExactMatch { map, .. } => map
                .get_key_value(text)
                .map(|(k, on_match)| (k.as_str(), on_match))
                .into_iter()
                .collect(),
            Self::PrefixMatch { tree, .. } => tree.find_all_prefix_entries(text),
            Self::Custom {
                lookup, entries, ..
            } => lookup
                .select(key)
                .into_iter()
                .filter_map(|i| entries.get(i))
                .map(|(label, on_match)| (label.as_str(), on_match))
                .collect(),
        }
    }

    /// Evaluate the tree against a context.
    ///
    /// No key, a key that selects no entry, and entries whose nested matchers
    /// all produced nothing are each a miss; the enclosing
    /// [`Matcher`](crate::Matcher) owns the fallback, so there is exactly one
    /// place a miss can be handled. An absent required key, or an undecided
    /// entry, is undecided and stops the prefix fall-through (D-069).
    pub fn evaluate(&self, ctx: &Ctx) -> crate::ActionMatchResult<A> {
        let Some(key) = self.key(ctx) else {
            return self.absent_key();
        };
        for (_, on_match) in self.candidates(&key) {
            match on_match.evaluate(ctx) {
                crate::ActionMatchResult::NoMatch => {}
                decided => return decided,
            }
        }
        crate::ActionMatchResult::NoMatch
    }

    /// What an absent key decides: undecided if required, a miss otherwise.
    pub(crate) fn absent_key(&self) -> crate::ActionMatchResult<A> {
        if self.input_required() {
            crate::ActionMatchResult::Undecided
        } else {
            crate::ActionMatchResult::NoMatch
        }
    }

    /// Which rule this tree applies, and what feeds it — for traces.
    pub(crate) fn trace_identity(&self) -> (crate::TreeKind, String) {
        match self {
            Self::ExactMatch { input, .. } => (crate::TreeKind::Exact, format!("{input:?}")),
            Self::PrefixMatch { input, .. } => (crate::TreeKind::Prefix, format!("{input:?}")),
            Self::Custom { input, .. } => (crate::TreeKind::Custom, format!("{input:?}")),
        }
    }

    /// Number of configured entries.
    pub fn len(&self) -> usize {
        match self {
            Self::ExactMatch { map, .. } => map.len(),
            Self::PrefixMatch { tree, .. } => tree.len(),
            Self::Custom { entries, .. } => entries.len(),
        }
    }

    /// Returns `true` if the tree has no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every outcome this tree can dispatch to.
    fn outcomes(&self) -> Box<dyn Iterator<Item = &OnMatch<Ctx, A>> + '_> {
        match self {
            Self::ExactMatch { map, .. } => Box::new(map.values()),
            Self::PrefixMatch { tree, .. } => Box::new(tree.values()),
            Self::Custom { entries, .. } => Box::new(entries.iter().map(|(_, om)| om)),
        }
    }

    /// Deepest nesting reachable through this tree's entries.
    ///
    /// A tree entry can hold a nested `Matcher`, which can hold another tree.
    /// While this did not exist, `Matcher::depth()` walked past tree entries
    /// entirely and such a config reported depth 1 — see `DECISIONS.md` D-045.
    pub(crate) fn depth(&self) -> usize {
        self.outcomes()
            .map(|om| match om {
                OnMatch::Action(_) => 0,
                OnMatch::Matcher(m) => m.depth(),
            })
            .max()
            .unwrap_or(0)
    }

    /// The dearest entry one lookup can evaluate, or for a prefix tree the
    /// dearest chain of prefixes, since a miss falls through to the next
    /// shorter one (D-055). A custom lookup may select every entry, so it costs
    /// them all, and its own comparisons.
    pub(crate) fn path_cost(&self) -> usize {
        match self {
            Self::ExactMatch { map, .. } => map.values().map(OnMatch::path_cost).max().unwrap_or(0),
            Self::PrefixMatch { tree, .. } => tree.max_chain_cost(&OnMatch::path_cost),
            Self::Custom {
                lookup, entries, ..
            } => lookup.cost() + entries.iter().map(|(_, om)| om.path_cost()).sum::<usize>(),
        }
    }

    /// Check this tree's width, and recurse into nested matchers.
    pub(crate) fn validate_widths(&self) -> Result<(), MatcherError> {
        if self.len() > crate::MAX_TREE_ENTRIES {
            return Err(MatcherError::TooManyTreeEntries {
                count: self.len(),
                max: crate::MAX_TREE_ENTRIES,
            });
        }

        for om in self.outcomes() {
            if let OnMatch::Matcher(nested) = om {
                nested.validate_widths()?;
            }
        }

        Ok(())
    }
}

impl<Ctx, A: Clone + Send + Sync + Debug + 'static> Debug for MatcherTree<Ctx, A> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ExactMatch { input, map, .. } => f
                .debug_struct("ExactMatch")
                .field("input", input)
                .field("entries", &map.len())
                .finish(),
            Self::PrefixMatch { input, tree, .. } => f
                .debug_struct("PrefixMatch")
                .field("input", input)
                .field("tree", tree)
                .finish(),
            Self::Custom { input, lookup, .. } => f
                .debug_struct("Custom")
                .field("input", input)
                .field("lookup", lookup)
                .finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone)]
    struct TestContext {
        path: String,
    }

    #[derive(Debug)]
    struct PathInput;

    impl DataInput<TestContext> for PathInput {
        fn get(&self, ctx: &TestContext) -> Option<MatchingData> {
            Some(MatchingData::String(ctx.path.clone()))
        }
    }

    fn exact(entries: Vec<(&str, &str)>) -> MatcherTree<TestContext, String> {
        MatcherTree::exact(
            Box::new(PathInput),
            entries
                .into_iter()
                .map(|(k, v)| (k, OnMatch::Action(v.to_string()))),
        )
        .expect("valid tree")
    }

    fn prefix(entries: Vec<(&str, &str)>) -> MatcherTree<TestContext, String> {
        MatcherTree::prefix(
            Box::new(PathInput),
            entries
                .into_iter()
                .map(|(k, v)| (k, OnMatch::Action(v.to_string()))),
        )
        .expect("valid tree")
    }

    fn ctx(path: &str) -> TestContext {
        TestContext { path: path.into() }
    }

    #[test]
    fn exact_lookup_hits_its_own_entry() {
        let tree = exact(vec![("/health", "health"), ("/ready", "ready")]);

        assert_eq!(
            tree.evaluate(&ctx("/health")).into_action(),
            Some("health".into())
        );
        assert_eq!(
            tree.evaluate(&ctx("/ready")).into_action(),
            Some("ready".into())
        );
    }

    #[test]
    fn exact_means_exact() {
        let tree = exact(vec![("/a", "a")]);

        // A miss is `None`. The fallback belongs to the enclosing `Matcher`,
        // so there is nothing here to fall back to — see D-044.
        assert_eq!(tree.evaluate(&ctx("/b")).into_action(), None);
        assert_eq!(tree.evaluate(&ctx("/ab")).into_action(), None);
    }

    #[test]
    fn prefix_lookup_takes_the_longest_match() {
        let tree = prefix(vec![("/", "root"), ("/api", "api"), ("/api/v2", "api_v2")]);

        assert_eq!(
            tree.evaluate(&ctx("/api/v2/users")).into_action(),
            Some("api_v2".into())
        );
        assert_eq!(
            tree.evaluate(&ctx("/api/v1/users")).into_action(),
            Some("api".into())
        );
        assert_eq!(
            tree.evaluate(&ctx("/other")).into_action(),
            Some("root".into())
        );
        assert_eq!(tree.evaluate(&ctx("nope")).into_action(), None);
    }

    #[test]
    fn a_duplicate_exact_key_is_rejected() {
        let err = MatcherTree::<TestContext, String>::exact(
            Box::new(PathInput),
            [
                ("/a", OnMatch::Action("first".to_string())),
                ("/a", OnMatch::Action("second".to_string())),
            ],
        )
        .unwrap_err();

        assert!(
            matches!(err, MatcherError::DuplicateTreeKey { ref key } if key == "/a"),
            "expected DuplicateTreeKey, got {err:?}"
        );
    }

    #[test]
    fn a_duplicate_prefix_key_is_rejected() {
        // `RadixTree::insert` returns the displaced value; discarding it would
        // drop the first rule for a duplicated prefix without a word.
        let err = MatcherTree::<TestContext, String>::prefix(
            Box::new(PathInput),
            [
                ("/api", OnMatch::Action("first".to_string())),
                ("/api", OnMatch::Action("second".to_string())),
            ],
        )
        .unwrap_err();

        assert!(
            matches!(err, MatcherError::DuplicateTreeKey { ref key } if key == "/api"),
            "expected DuplicateTreeKey, got {err:?}"
        );
    }

    #[test]
    fn an_input_declaring_a_non_string_type_is_rejected_at_construction() {
        #[derive(Debug)]
        struct BoolInput;

        impl DataInput<TestContext> for BoolInput {
            fn get(&self, _ctx: &TestContext) -> Option<MatchingData> {
                Some(MatchingData::Bool(true))
            }
            fn data_type(&self) -> &'static str {
                "bool"
            }
        }

        let err = MatcherTree::<TestContext, String>::exact(
            Box::new(BoolInput),
            [("true", OnMatch::Action("yes".to_string()))],
        )
        .unwrap_err();

        assert!(
            matches!(err, MatcherError::IncompatibleTypes { .. }),
            "expected IncompatibleTypes, got {err:?}"
        );
    }

    #[test]
    fn an_input_that_lies_about_its_type_still_silently_misses() {
        // This is finding F17, not a gap in the check above. `data_type()`
        // defaults to `"string"` (`data_input.rs`), so an input that returns
        // `Int` without overriding it *declares* itself a string. Construction
        // cannot catch that, and the lookup then finds nothing.
        //
        // The test exists to pin the residue: the construction check is worth
        // having, and it is bounded by the default. Closing F17 is what would
        // make this case impossible, and that is not this change.
        #[derive(Debug)]
        struct UndeclaredIntInput;

        impl DataInput<TestContext> for UndeclaredIntInput {
            fn get(&self, _ctx: &TestContext) -> Option<MatchingData> {
                Some(MatchingData::Int(42))
            }
        }

        let tree = MatcherTree::<TestContext, String>::exact(
            Box::new(UndeclaredIntInput),
            [("42", OnMatch::Action("matched".to_string()))],
        )
        .expect("declares itself a string, so it loads");

        assert_eq!(tree.evaluate(&ctx("ignored")).into_action(), None);
    }

    #[test]
    fn len_counts_entries_for_both_kinds() {
        assert_eq!(exact(vec![("/a", "a"), ("/b", "b")]).len(), 2);
        assert_eq!(prefix(vec![("/a", "a"), ("/b", "b"), ("/c", "c")]).len(), 3);
        assert!(exact(vec![]).is_empty());
    }
}
