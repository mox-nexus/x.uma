//! rumi-cel: the xDS `CelMatcher` for [`rumi_core`] (D-072, D-080).
//!
//! [`CelMatcher`] holds one compiled [CEL](https://cel.dev) expression. A
//! domain hands it [`CelVariables`] through a `DataInput` whose `data_type` is
//! [`DATA_TYPE`]:
//!
//! ```
//! use rumi_cel::{CelMatcher, CelVariables};
//! use rumi_core::{InputMatcher, MatchResult};
//!
//! let matcher = CelMatcher::new("tool == 'Bash' && args.exists(a, a == '-rf')").unwrap();
//! let args = serde_json::json!(["-rf", "/"]);
//! let variables = CelVariables::new([("tool", &"Bash".into()), ("args", &args)]);
//!
//! assert_eq!(matcher.matches(&variables.into()), MatchResult::Matched);
//! ```
//!
//! # What is refused when the config loads
//!
//! An expression is short and its cost need not be, so [`CelMatcher::new`]
//! refuses three things, each with a message that says what to write instead:
//!
//! - **A function CEL here does not have**, `timestamp` and `duration`
//!   included.
//! - **`matches` with a pattern that is not a literal.** Patterns are compiled
//!   once, with the engine's own regex limits.
//! - **A loop over a value computed from another loop.** Nested, such loops
//!   double a value at every level, and no count of iterations sees it.
//!
//! At evaluation an expression may loop [`MAX_ITERATIONS`] times in all.

mod check;
mod matcher;
mod variables;

pub use matcher::{CelMatcher, CelMatcherConfig, MAX_ITERATIONS};
pub use variables::{CelVariables, DATA_TYPE};

/// The crate README's Rust blocks, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
