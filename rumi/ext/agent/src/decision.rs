//! `xuma.agent.v1.Decision`: the one action the domain loads.

use rumi_config::xuma::agent::v1 as proto;
use rumi_core::MatcherError;

/// What a [`Decision`] says.
///
/// A caller treats a verdict it does not know as not [`Verdict::Allow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verdict {
    /// Proceed, explicitly.
    Allow,
    /// Refuse what the event is about.
    Deny,
    /// A person must approve.
    Ask,
}

/// What a rule says about the event. No match is not an allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    verdict: Verdict,
    reason: String,
}

impl Decision {
    /// # Errors
    ///
    /// [`MatcherError::EmptyIdentifier`] for an empty `reason` on deny or
    /// ask: the reason is what the person or the agent is shown.
    pub fn new(verdict: Verdict, reason: impl Into<String>) -> Result<Self, MatcherError> {
        let reason = reason.into();
        if reason.is_empty() && verdict != Verdict::Allow {
            return Err(MatcherError::EmptyIdentifier {
                what: "reason of a deny or ask decision",
            });
        }
        Ok(Self { verdict, reason })
    }

    /// The verdict.
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        self.verdict
    }

    /// The reason; empty only on an allow.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// Loads `xuma.agent.v1.Decision`.
pub(crate) struct DecisionFactory;

impl rumi_core::ActionFactory<Decision> for DecisionFactory {
    type Config = proto::Decision;

    fn from_config(config: Self::Config) -> Result<Decision, MatcherError> {
        let verdict = match proto::Verdict::try_from(config.verdict) {
            Ok(proto::Verdict::Allow) => Verdict::Allow,
            Ok(proto::Verdict::Deny) => Verdict::Deny,
            Ok(proto::Verdict::Ask) => Verdict::Ask,
            Ok(proto::Verdict::Unspecified) | Err(_) => {
                return Err(MatcherError::InvalidConfig {
                    source:
                        "a Decision needs a verdict: VERDICT_ALLOW, VERDICT_DENY or VERDICT_ASK"
                            .into(),
                })
            }
        };
        Decision::new(verdict, config.reason)
    }
}
