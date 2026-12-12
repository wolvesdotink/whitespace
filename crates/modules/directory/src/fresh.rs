//! How old an answer the hub serves, and how long a cache may keep it
//! (sections 10 and 13 of `docs/protocol/directory.md`).
//!
//! Section 13 bounds the age of a served answer by 43200 seconds and asks
//! the binding to let caches keep answers for up to that long. Both are
//! measured from the answered at, so the two together must stay within
//! 43200 seconds:
//!
//! - The hub reuses a stored answer only while it is younger than
//!   [`REFRESH_AGE_SECS`], 21600 seconds, at the hub clock reading it
//!   decides by, and signs a new one otherwise.
//! - It sends `Cache-Control: public, max-age=N` with N = 43200 minus the
//!   answer's age at the stored final hub clock reading of the request, by
//!   `cache_seconds`, and the oldest answer of a response decides N. N is
//!   never more than the rest of the directory key's signing window: a
//!   cache does not keep an answer after the hub itself stopped serving.
//!   A
//!   cache that adds its own time to the age, as HTTP caches do with
//!   `Age`, never serves the answer later than 43200 seconds after its
//!   answered at by the hub clock. A request reads the clock at most a few
//!   times within one transaction, so N stays close to 21600 or more.
//!
//! Ages are measured by the hub clock, the clock that never goes back.
//! After the system time goes back, the hub clock stands still until the
//! system time catches up, and an answer's age by the hub clock grows
//! more slowly than real time until then. The bound holds by the hub
//! clock, as section 13 states it, not by real time.

use ws_protocol::UnixTime;
use ws_protocol::limits::MAX_SERVED_ANSWER_AGE_SECS;

/// The age at which the hub signs an answer again instead of serving the
/// stored one: half the serving bound, so a cache can keep every answer
/// the hub serves for at least the other half.
pub const REFRESH_AGE_SECS: u64 = MAX_SERVED_ANSWER_AGE_SECS / 2;

/// Whether the hub may serve a stored answer with `answered_at` at `now`,
/// a reading of the hub clock: it is not dated after `now` and is younger
/// than [`REFRESH_AGE_SECS`].
pub(crate) fn reusable(answered_at: UnixTime, now: UnixTime) -> bool {
    answered_at <= now && now.as_secs() - answered_at.as_secs() < REFRESH_AGE_SECS
}

/// How long a cache may keep an answer with `answered_at` that the hub
/// serves at `now`, while the hub may sign with its directory key until
/// `until`: 43200 seconds minus its age, but no longer than the rest of
/// the signing window, and 0 for an answer at least that old, dated after
/// `now`, or served at or after `until`.
pub(crate) fn cache_seconds(answered_at: UnixTime, now: UnixTime, until: UnixTime) -> u64 {
    if answered_at > now {
        return 0;
    }
    let age_left = MAX_SERVED_ANSWER_AGE_SECS.saturating_sub(now.as_secs() - answered_at.as_secs());
    age_left.min(until.as_secs().saturating_sub(now.as_secs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    /// The end of a signing window that ends after every time here.
    fn far() -> UnixTime {
        UnixTime::NEVER
    }

    #[test]
    fn a_cache_keeps_an_answer_no_longer_than_the_signing_window() {
        let at = 1_800_000_000;
        // 100 seconds of the window left: a fresh answer gets 100, not
        // 43200, and a reused one the smaller of the two.
        assert_eq!(cache_seconds(t(at), t(at), t(at + 100)), 100);
        assert_eq!(cache_seconds(t(at), t(at + 21_599), t(at + 21_699)), 100);
        assert_eq!(cache_seconds(t(at), t(at + 21_599), t(at + 50_000)), 21_601);
        assert_eq!(cache_seconds(t(at), t(at + 99), t(at + 100)), 1);
        assert_eq!(cache_seconds(t(at), t(at + 100), t(at + 100)), 0);
        assert_eq!(cache_seconds(t(at), t(at + 101), t(at + 100)), 0);
    }

    #[test]
    fn the_refresh_age_is_half_the_serving_bound() {
        assert_eq!(REFRESH_AGE_SECS, 21_600);
        assert_eq!(MAX_SERVED_ANSWER_AGE_SECS, 43_200);
    }

    #[test]
    fn an_answer_is_reused_below_the_refresh_age_only() {
        let at = 1_800_000_000;
        assert!(reusable(t(at), t(at)));
        assert!(reusable(t(at), t(at + REFRESH_AGE_SECS - 1)));
        assert!(!reusable(t(at), t(at + REFRESH_AGE_SECS)));
        assert!(!reusable(t(at), t(at + REFRESH_AGE_SECS + 1)));
        // Dated after now: never reused.
        assert!(!reusable(t(at + 1), t(at)));
    }

    #[test]
    fn a_cache_keeps_an_answer_until_43200_seconds_after_its_answered_at() {
        let at = 1_800_000_000;
        assert_eq!(cache_seconds(t(at), t(at), far()), 43_200);
        assert_eq!(cache_seconds(t(at), t(at + 1), far()), 43_199);
        // The oldest answer the hub serves: the cache keeps it 21601 more.
        assert_eq!(
            cache_seconds(t(at), t(at + REFRESH_AGE_SECS - 1), far()),
            21_601
        );
        assert_eq!(cache_seconds(t(at), t(at + 43_199), far()), 1);
        assert_eq!(cache_seconds(t(at), t(at + 43_200), far()), 0);
        assert_eq!(cache_seconds(t(at), t(at + 43_201), far()), 0);
        assert_eq!(cache_seconds(t(at + 1), t(at), far()), 0);
        // Every age the hub serves, plus what the cache may keep, is
        // exactly the bound.
        for age in [0, 1, 21_599] {
            assert_eq!(age + cache_seconds(t(at), t(at + age), far()), 43_200);
        }
    }

    #[test]
    fn the_top_of_the_u64_range_neither_overflows_nor_reuses_wrongly() {
        let max = u64::MAX;
        assert!(reusable(t(max), t(max)));
        assert!(reusable(t(max - REFRESH_AGE_SECS + 1), t(max)));
        assert!(!reusable(t(max - REFRESH_AGE_SECS), t(max)));
        // No window reaches past the top of `u64`, so nothing is left of
        // it there.
        assert_eq!(cache_seconds(t(max), t(max), far()), 0);
        assert_eq!(cache_seconds(t(max - 1), t(max - 1), far()), 1);
        assert_eq!(cache_seconds(t(0), t(max), far()), 0);
        assert!(!reusable(t(0), t(max)));
    }
}
