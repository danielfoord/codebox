//! Code intelligence: how web and a runner start, relay and end a rust-analyzer session.
//! See docs/architecture.md, *Code intelligence*.

use serde::{Deserialize, Serialize};

use crate::project::Channel;

crate::id::uuid_id! {
    /// An analyzer session's id. Web creates it; the browser never sees it.
    SessionId
}

/// Web asks the `analyzers` queue group for a session, as a NATS request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartAnalyzer {
    pub session: SessionId,
    pub channel: Channel,
}

/// A runner's answer to [`StartAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StartReply {
    /// The runner holds the session; its messages flow on the session's subjects from now on.
    Started,
    Refused {
        reason: AnalyzerFailure,
    },
}

/// The runner's last word on a session, on its `ended` subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEnded {
    pub reason: AnalyzerFailure,
}

/// Every reason an analyzer session ends or doesn't start. The browser gets it as the reason of a
/// WebSocket close with [`SESSION_ENDED_CLOSE_CODE`] and words it for people
/// (`analyzerMessages` in resources/js/lib/analyzer.ts); the messages here are for logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum AnalyzerFailure {
    #[error("no runner had a free analyzer slot")]
    Capacity,
    #[error("the session was idle for too long")]
    Idle,
    #[error("the session reached its maximum lifetime")]
    Lifetime,
    #[error("rust-analyzer exited")]
    Crashed,
    #[error("the runner stopped answering")]
    Lost,
    #[error("the analyzer service is unavailable")]
    Unavailable,
    #[error("this address has too many sessions open")]
    TooManySessions,
    #[error("the browser sent more than a session allows")]
    OverLimit,
}

impl AnalyzerFailure {
    /// The wire name, also used as the WebSocket close reason.
    pub fn code(self) -> &'static str {
        match self {
            AnalyzerFailure::Capacity => "capacity",
            AnalyzerFailure::Idle => "idle",
            AnalyzerFailure::Lifetime => "lifetime",
            AnalyzerFailure::Crashed => "crashed",
            AnalyzerFailure::Lost => "lost",
            AnalyzerFailure::Unavailable => "unavailable",
            AnalyzerFailure::TooManySessions => "too_many_sessions",
            AnalyzerFailure::OverLimit => "over_limit",
        }
    }
}

/// The WebSocket close code for a session that ended for an [`AnalyzerFailure`], named in the close
/// reason. 4000–4999 is the range RFC 6455 leaves to applications.
pub const SESSION_ENDED_CLOSE_CODE: u16 = 4000;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn failure_codes_match_the_wire_format() {
        for failure in [
            AnalyzerFailure::Capacity,
            AnalyzerFailure::Idle,
            AnalyzerFailure::Lifetime,
            AnalyzerFailure::Crashed,
            AnalyzerFailure::Lost,
            AnalyzerFailure::Unavailable,
            AnalyzerFailure::TooManySessions,
            AnalyzerFailure::OverLimit,
        ] {
            assert_eq!(
                serde_json::to_value(failure).unwrap(),
                json!(failure.code())
            );
        }
    }

    #[test]
    fn start_replies_have_a_stable_wire_format() {
        assert_eq!(
            serde_json::to_value(StartReply::Started).unwrap(),
            json!({ "type": "started" })
        );
        assert_eq!(
            serde_json::to_value(StartReply::Refused {
                reason: AnalyzerFailure::Capacity
            })
            .unwrap(),
            json!({ "type": "refused", "reason": "capacity" })
        );
    }
}
