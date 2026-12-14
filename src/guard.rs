//! The login guard (ADR-0001 §6): how long after one password attempt the
//! next one is allowed.
//!
//! Garmin blocks an account for about 48 hours after repeated logins, and a
//! blocked account cannot be used at all, so connectstack is strict. Every
//! password attempt is recorded in the session store *before* it is sent,
//! and the record decides when the next one may go out.

use std::fmt;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

/// How a password attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AttemptOutcome {
    /// Recorded before sending and never updated: the process stopped
    /// mid-login. Treated as a failure.
    Pending,
    /// Logged in.
    Succeeded,
    /// Garmin asked for a one-time code.
    MfaRequired,
    /// Rejected, blocked, or failed some other way.
    Failed,
    /// Garmin answered 429.
    RateLimited,
}

/// One password attempt: when, and how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LoginAttempt {
    /// When it was sent.
    pub at: Timestamp,
    /// How it ended.
    pub outcome: AttemptOutcome,
}

impl LoginAttempt {
    /// An attempt at `at` that ended with `outcome`, e.g. for a custom
    /// store or a test.
    #[must_use]
    pub fn new(at: Timestamp, outcome: AttemptOutcome) -> Self {
        Self { at, outcome }
    }
}

/// Why the guard refuses a login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CooldownReason {
    /// A login was attempted recently. Applies to unattended logins only.
    RecentAttempt,
    /// The last attempt failed. Applies to unattended logins only.
    FailedAttempt,
    /// The last attempt was rate limited. Applies to every login: trying
    /// inside Garmin's block extends it.
    RateLimited,
}

impl fmt::Display for CooldownReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RecentAttempt => "a login was attempted recently",
            Self::FailedAttempt => "the last login failed",
            Self::RateLimited => "the last login was rate limited",
        })
    }
}

const HOUR: u64 = 3600;
const FLOOR: Duration = Duration::from_secs(6 * HOUR);
const AFTER_FAILURE: Duration = Duration::from_secs(24 * HOUR);
const AFTER_RATE_LIMIT: Duration = Duration::from_secs(48 * HOUR);

/// How long the guard waits after each kind of attempt.
///
/// The defaults are ADR-0001's: 6 hours after any attempt, 24 after a
/// failure, 48 after a 429. They can be lengthened, never shortened: a
/// shorter wait is how accounts get blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginGuard {
    floor: Duration,
    after_failure: Duration,
    after_rate_limit: Duration,
}

impl Default for LoginGuard {
    fn default() -> Self {
        Self {
            floor: FLOOR,
            after_failure: AFTER_FAILURE,
            after_rate_limit: AFTER_RATE_LIMIT,
        }
    }
}

impl LoginGuard {
    /// A guard with these waits; any shorter than the default is raised to
    /// it.
    #[must_use]
    pub fn new(floor: Duration, after_failure: Duration, after_rate_limit: Duration) -> Self {
        Self {
            floor: floor.max(FLOOR),
            after_failure: after_failure.max(AFTER_FAILURE),
            after_rate_limit: after_rate_limit.max(AFTER_RATE_LIMIT),
        }
    }

    /// When a login *without* a person (a refresh token that died) is
    /// refused: until when, and why. `None` when it is allowed.
    #[must_use]
    pub fn unattended_block(
        &self,
        last: Option<&LoginAttempt>,
        now: Timestamp,
    ) -> Option<(Timestamp, CooldownReason)> {
        let last = last?;
        let (wait, reason) = match last.outcome {
            AttemptOutcome::Succeeded | AttemptOutcome::MfaRequired => {
                (self.floor, CooldownReason::RecentAttempt)
            }
            AttemptOutcome::Pending | AttemptOutcome::Failed => {
                (self.after_failure, CooldownReason::FailedAttempt)
            }
            AttemptOutcome::RateLimited => (self.after_rate_limit, CooldownReason::RateLimited),
        };
        until(last.at, wait, now).map(|until| (until, reason))
    }

    /// When a login a person asked for is refused: only inside a rate-limit
    /// block, and only without `force`.
    #[must_use]
    pub fn attended_block(
        &self,
        last: Option<&LoginAttempt>,
        now: Timestamp,
        force: bool,
    ) -> Option<(Timestamp, CooldownReason)> {
        let last = last?;
        if force || last.outcome != AttemptOutcome::RateLimited {
            return None;
        }
        until(last.at, self.after_rate_limit, now).map(|until| (until, CooldownReason::RateLimited))
    }
}

/// `at + wait`, if that is still after `now`. An overflowing sum blocks
/// for good rather than not at all.
fn until(at: Timestamp, wait: Duration, now: Timestamp) -> Option<Timestamp> {
    let until = SignedDuration::try_from(wait)
        .ok()
        .and_then(|wait| at.checked_add(wait).ok())
        .unwrap_or(Timestamp::MAX);
    (now < until).then_some(until)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: i64 = 1_800_000_000;
    const H: i64 = 3600;

    fn attempt(outcome: AttemptOutcome) -> LoginAttempt {
        LoginAttempt::new(Timestamp::from_second(AT).unwrap(), outcome)
    }

    fn after(hours: i64) -> Timestamp {
        Timestamp::from_second(AT + hours * H).unwrap()
    }

    #[test]
    fn nothing_recorded_allows_everything() {
        let guard = LoginGuard::default();
        assert_eq!(guard.unattended_block(None, after(0)), None);
        assert_eq!(guard.attended_block(None, after(0), false), None);
    }

    #[test]
    fn unattended_waits_follow_the_outcome() {
        let guard = LoginGuard::default();
        let cases = [
            (AttemptOutcome::Succeeded, 6, CooldownReason::RecentAttempt),
            (
                AttemptOutcome::MfaRequired,
                6,
                CooldownReason::RecentAttempt,
            ),
            (AttemptOutcome::Failed, 24, CooldownReason::FailedAttempt),
            // A crash mid-login counts as a failure.
            (AttemptOutcome::Pending, 24, CooldownReason::FailedAttempt),
            (AttemptOutcome::RateLimited, 48, CooldownReason::RateLimited),
        ];
        for (outcome, hours, reason) in cases {
            let last = attempt(outcome);
            assert_eq!(
                guard.unattended_block(Some(&last), after(hours - 1)),
                Some((after(hours), reason)),
                "{outcome:?}"
            );
            assert_eq!(
                guard.unattended_block(Some(&last), after(hours)),
                None,
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn a_person_is_held_back_only_by_a_rate_limit_and_force_overrides_it() {
        let guard = LoginGuard::default();
        for outcome in [
            AttemptOutcome::Succeeded,
            AttemptOutcome::Failed,
            AttemptOutcome::Pending,
        ] {
            assert_eq!(
                guard.attended_block(Some(&attempt(outcome)), after(0), false),
                None
            );
        }
        let limited = attempt(AttemptOutcome::RateLimited);
        assert_eq!(
            guard.attended_block(Some(&limited), after(47), false),
            Some((after(48), CooldownReason::RateLimited))
        );
        assert_eq!(guard.attended_block(Some(&limited), after(47), true), None);
        assert_eq!(guard.attended_block(Some(&limited), after(48), false), None);
    }

    #[test]
    fn waits_can_be_lengthened_but_not_shortened() {
        let guard = LoginGuard::new(
            Duration::ZERO,
            Duration::from_secs(1),
            Duration::from_secs(72 * 3600),
        );
        assert_eq!(guard.floor, FLOOR);
        assert_eq!(guard.after_failure, AFTER_FAILURE);
        assert_eq!(guard.after_rate_limit, Duration::from_secs(72 * 3600));
    }
}
