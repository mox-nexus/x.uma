//! `TreeLookup` — the extension point behind xDS `MatcherTree.custom_match`.

use crate::{MatcherError, MatchingData};
use std::fmt::Debug;

/// Picks which entries of a [`MatcherTree`](crate::MatcherTree) a value selects.
///
/// A lookup holds the keys and the tree holds the outcomes, so nesting,
/// budgets, `required` and traces work as they do for the built-in maps.
/// Non-generic like [`InputMatcher`](crate::InputMatcher), so one lookup
/// serves every domain.
pub trait TreeLookup: Send + Sync + Debug {
    /// The positions of the entries `value` selects, in the order to try them.
    /// The next is tried only if a nested matcher under this one matched
    /// nothing (D-055). A position past the last entry selects nothing.
    fn select(&self, value: &MatchingData) -> Vec<usize>;

    /// The input types this lookup reads. An input of another type is refused
    /// when the config loads.
    fn supported_types(&self) -> &[&'static str];

    /// How many comparisons one `select` can make, counted against
    /// [`MAX_PREDICATES_PER_EVALUATION`](crate::MAX_PREDICATES_PER_EVALUATION).
    fn cost(&self) -> usize;
}

/// The lookup of xDS `Int64RangeMatcher`: an entry is selected if any of its
/// ranges holds the number, and entries are tried in written order.
#[derive(Debug, Clone)]
pub struct Int64RangeLookup {
    /// Each range as `[start, end)`, with the entry it selects.
    ranges: Vec<(std::ops::Range<i64>, usize)>,
}

impl Int64RangeLookup {
    /// One item per entry: the `[start, end)` ranges that select it.
    ///
    /// # Errors
    ///
    /// [`MatcherError::InvalidConfig`] if there is no entry, an entry has no
    /// range, or a range holds no number. Each is a rule that never fires.
    pub fn new(entries: Vec<Vec<std::ops::Range<i64>>>) -> Result<Self, MatcherError> {
        let refuse = |source: String| Err(MatcherError::InvalidConfig { source });
        if entries.is_empty() {
            return refuse("Int64RangeMatcher needs at least one of 'rangeMatchers'".into());
        }
        let mut flat = Vec::new();
        for (entry, ranges) in entries.into_iter().enumerate() {
            if ranges.is_empty() {
                return refuse(format!("Int64RangeMatcher: entry {entry} has no 'ranges'"));
            }
            for range in ranges {
                if range.is_empty() {
                    return refuse(format!(
                        "Int64RangeMatcher: range [{}, {}) contains no number",
                        range.start, range.end
                    ));
                }
                flat.push((range, entry));
            }
        }
        Ok(Self { ranges: flat })
    }
}

impl TreeLookup for Int64RangeLookup {
    fn select(&self, value: &MatchingData) -> Vec<usize> {
        let MatchingData::Int(n) = value else {
            return Vec::new();
        };
        let mut entries: Vec<usize> = self
            .ranges
            .iter()
            .filter(|(range, _)| range.contains(n))
            .map(|(_, entry)| *entry)
            .collect();
        // Two ranges of one entry can overlap, and are adjacent here.
        entries.dedup();
        entries
    }

    fn supported_types(&self) -> &[&'static str] {
        &["int"]
    }

    fn cost(&self) -> usize {
        self.ranges.len()
    }
}

#[cfg(feature = "registry")]
mod config {
    use super::{Int64RangeLookup, TreeLookup};
    use crate::input_matcher::Int64RangeConfig;
    use crate::registry::TreeLookupFactory;
    use crate::MatcherError;
    use serde::Deserialize;

    /// `Int64RangeMatcher` without its `on_match`es, which the tree holds.
    #[derive(Debug, Clone, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Int64RangeLookupConfig {
        /// One per entry, in order.
        #[serde(default)]
        pub range_matchers: Vec<RangesConfig>,
    }

    /// The ranges that select one entry.
    #[derive(Debug, Clone, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RangesConfig {
        /// Any of these selects the entry.
        #[serde(default)]
        pub ranges: Vec<Int64RangeConfig>,
    }

    impl TreeLookupFactory for Int64RangeLookup {
        type Config = Int64RangeLookupConfig;

        fn from_config(config: Self::Config) -> Result<Box<dyn TreeLookup>, MatcherError> {
            let entries = config
                .range_matchers
                .into_iter()
                .map(|m| m.ranges.into_iter().map(|r| r.start..r.end).collect())
                .collect();
            Ok(Box::new(Int64RangeLookup::new(entries)?))
        }
    }
}
