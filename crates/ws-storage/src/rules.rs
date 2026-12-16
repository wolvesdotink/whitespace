//! The time rules of sections 10.3, 10.4 and 13, as pure functions.
//!
//! The state store applies these under its locks. Keeping them here, free
//! of I/O, lets the property tests check them over the whole range of
//! times, including the largest `u64`.

use ws_protocol::UnixTime;
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_LEASE_DELIVERY_SECS, UPLOAD_HOLD_SECS};

/// The completion deadline of an upload, section 10.3: the grant's expires
/// at plus the clock skew. An upload completes only while the provider
/// clock is before it. The sum saturates, section 13.
pub fn completion_deadline(grant_expires_at: UnixTime) -> UnixTime {
    grant_expires_at.saturating_add(MAX_CLOCK_SKEW_SECS)
}

/// Whether `clock` is before the completion deadline of a grant that
/// expires at `grant_expires_at`. Steps 4, 1 and 2 of section 10.3 all
/// use this test.
pub fn before_deadline(grant_expires_at: UnixTime, clock: UnixTime) -> bool {
    clock < completion_deadline(grant_expires_at)
}

/// Whether a grant record may be removed, section 10.3 "Removing a
/// record": once the provider clock is at or after the grant's expires at
/// plus the clock skew. This is the exact complement of
/// [`before_deadline`], so a record is kept as long as any step could
/// still use it.
pub fn record_removable(grant_expires_at: UnixTime, clock: UnixTime) -> bool {
    !before_deadline(grant_expires_at, clock)
}

/// Whether an object with this retain until is live at `clock`, section
/// 10.4: while the clock is before the retain until plus the clock skew.
/// [`UnixTime::NEVER`] is tested first and never passes, section 13.
pub fn is_live(retain_until: UnixTime, clock: UnixTime) -> bool {
    retain_until == UnixTime::NEVER || clock < retain_until.saturating_add(MAX_CLOCK_SKEW_SECS)
}

/// The first clock value at which an object with this retain until is no
/// longer live: the retain until plus the clock skew, saturated.
/// [`UnixTime::NEVER`] for a retain until without end, which never passes.
/// At a result of [`UnixTime::NEVER`] that comes from saturation, the
/// object ends only at the largest clock value; [`is_live`] decides.
pub fn live_until(retain_until: UnixTime) -> UnixTime {
    retain_until.saturating_add(MAX_CLOCK_SKEW_SECS)
}

/// The retain until after raising `current` to `to`, section 10.4. A
/// retain until only moves later. `None` means that the content id has no
/// retain until yet, which the raise creates.
pub fn raise(current: Option<UnixTime>, to: UnixTime) -> UnixTime {
    match current {
        Some(current) if current >= to => current,
        _ => to,
    }
}

/// The latest end an upload hold can have: one second before
/// [`UnixTime::NEVER`]. A hold is always finite, section 13, so a hold
/// that would reach past this value stops here and never turns into the
/// no-end value of a lease.
pub const LATEST_HOLD_END: UnixTime = UnixTime::from_secs(u64::MAX - 1);

/// The end of the upload hold that starts at `clock`, section 10.4. The
/// sum saturates at [`LATEST_HOLD_END`], section 13.
pub fn upload_hold_end(clock: UnixTime) -> UnixTime {
    clock.saturating_add(UPLOAD_HOLD_SECS).min(LATEST_HOLD_END)
}

/// The latest time `end` for which the clock reading `clock` is at or
/// after `end` plus the clock skew, saturated, or `None` if no such time
/// exists yet. So a time `end` has passed with the skew at `clock` exactly
/// when `end` is at most this bound.
///
/// The state store uses it to find candidates. A grant record may be
/// removed exactly when its grant's expires at is at most the bound, see
/// [`record_removable`]. An object is not live exactly when its retain
/// until is at most the bound and is not [`UnixTime::NEVER`], see
/// [`is_live`]. At the largest clock value every time is at most the
/// bound, because every sum saturates there. The decisions check again
/// under their locks.
pub fn passed_bound(clock: UnixTime) -> Option<UnixTime> {
    if clock == UnixTime::NEVER {
        return Some(clock);
    }
    clock
        .as_secs()
        .checked_sub(MAX_CLOCK_SKEW_SECS)
        .map(UnixTime::from_secs)
}

/// How long the provider keeps an ended account on its list (rule 6 of
/// the state store), counted from the reading of the first sweep that
/// read the entry, a reading taken after the ending committed: 4200
/// seconds.
///
/// Why this long. The hub signs a lease of an account only before it
/// deletes the account, so before that reading R is taken. The hub's clock
/// is at most the clock skew ahead of the provider's, so the lease's issued
/// at is at most R plus 300 seconds. Check 3 of section 10.4 refuses a
/// lease once the provider clock reaches its issued at plus 3600 plus
/// 300 seconds, so at R plus 4200 seconds at the latest. From that reading
/// on, every lease the list would refuse is refused as expired.
pub const ENDING_KEPT_SECS: u64 = MAX_LEASE_DELIVERY_SECS + 2 * MAX_CLOCK_SKEW_SECS;

/// Whether an ended account first seen at `seen_at` may leave the list at
/// `clock`: once the clock is at or after `seen_at` plus
/// [`ENDING_KEPT_SECS`]. The sum saturates.
pub fn ending_removable(seen_at: UnixTime, clock: UnixTime) -> bool {
    clock >= seen_at.saturating_add(ENDING_KEPT_SECS)
}

/// The latest `seen_at` that [`ending_removable`] lets go at `clock`, or
/// `None` if none does yet. At the largest clock value every entry goes,
/// because every sum saturates there.
pub fn ending_bound(clock: UnixTime) -> Option<UnixTime> {
    if clock == UnixTime::NEVER {
        return Some(clock);
    }
    clock
        .as_secs()
        .checked_sub(ENDING_KEPT_SECS)
        .map(UnixTime::from_secs)
}

/// How long a provider may go without a fresh delist page before it
/// alerts its operator, in seconds of its provider clock: six poll
/// intervals, section 16.3. Not a parser limit.
pub const DELIST_ALERT_SECS: u64 = 1800;

/// Whether a provider that last verified a fresh delist page at
/// `fresh_since` should alert its operator at `clock`, section 16.3: once
/// the clock is at or after `fresh_since` plus [`DELIST_ALERT_SECS`]. The
/// sum saturates.
pub fn delist_feed_stale(fresh_since: UnixTime, clock: UnixTime) -> bool {
    clock >= fresh_since.saturating_add(DELIST_ALERT_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    /// Any time, with the edges of the range, where sums saturate, as
    /// likely as the rest.
    fn edge_time() -> impl Strategy<Value = u64> {
        prop_oneof![
            any::<u64>(),
            0u64..1000,
            (u64::MAX - 1000)..=u64::MAX,
            Just(u64::MAX),
            Just(u64::MAX - 1),
            Just(u64::MAX - MAX_CLOCK_SKEW_SECS),
        ]
    }

    #[test]
    fn ending_edges() {
        assert_eq!(ENDING_KEPT_SECS, 4200);
        assert!(!ending_removable(t(1000), t(5199)));
        assert!(ending_removable(t(1000), t(5200)));
        assert_eq!(ending_bound(t(5200)), Some(t(1000)));
        assert_eq!(ending_bound(t(4199)), None);
        assert_eq!(ending_bound(UnixTime::NEVER), Some(UnixTime::NEVER));
    }

    proptest! {
        /// The bound lets go exactly the entries the rule lets go.
        #[test]
        fn ending_bound_matches_the_rule(seen in edge_time(), clock in edge_time()) {
            let (seen, clock) = (t(seen), t(clock));
            let by_bound = ending_bound(clock).is_some_and(|bound| seen <= bound);
            prop_assert_eq!(by_bound, ending_removable(seen, clock));
        }
    }

    #[test]
    fn deadline_edges() {
        assert!(before_deadline(t(1000), t(1299)));
        assert!(!before_deadline(t(1000), t(1300)));
        assert!(record_removable(t(1000), t(1300)));
        assert!(!record_removable(t(1000), t(1299)));
        // Saturation: a grant that expires near the top of the range has
        // its deadline at the largest value.
        assert_eq!(completion_deadline(t(u64::MAX - 1)), UnixTime::NEVER);
    }

    #[test]
    fn liveness_edges() {
        assert!(is_live(t(1000), t(1299)));
        assert!(!is_live(t(1000), t(1300)));
        assert!(is_live(UnixTime::NEVER, UnixTime::NEVER));
        assert!(!is_live(t(u64::MAX - 1), UnixTime::NEVER));
        assert!(is_live(t(u64::MAX - 1), t(u64::MAX - 1)));
    }

    #[test]
    fn live_until_is_the_first_clock_reading_that_is_not_live() {
        assert_eq!(live_until(t(1000)), t(1300));
        assert!(is_live(t(1000), t(1299)) && !is_live(t(1000), live_until(t(1000))));
        assert_eq!(live_until(UnixTime::NEVER), UnixTime::NEVER);
    }

    #[test]
    fn raise_creates_and_only_moves_later() {
        assert_eq!(raise(None, t(5)), t(5));
        assert_eq!(raise(Some(t(9)), t(5)), t(9));
        assert_eq!(raise(Some(t(5)), t(9)), t(9));
        assert_eq!(raise(Some(t(5)), UnixTime::NEVER), UnixTime::NEVER);
        assert_eq!(raise(Some(UnixTime::NEVER), t(5)), UnixTime::NEVER);
    }

    #[test]
    fn upload_hold_is_six_hours() {
        assert_eq!(upload_hold_end(t(100)), t(100 + 21_600));
        // Near the top of the range the hold stays finite.
        assert_eq!(upload_hold_end(t(u64::MAX - 21_600)), LATEST_HOLD_END);
        assert_eq!(upload_hold_end(t(u64::MAX - 5)), LATEST_HOLD_END);
        assert_eq!(upload_hold_end(UnixTime::NEVER), LATEST_HOLD_END);
        assert!(upload_hold_end(t(u64::MAX - 5)) != UnixTime::NEVER);
    }

    #[test]
    fn the_bound_at_the_top_of_the_range() {
        let max = UnixTime::NEVER;
        // At the largest clock value every finite time has passed.
        assert_eq!(passed_bound(max), Some(max));
        assert!(!is_live(t(u64::MAX - 1), max));
        assert!(record_removable(t(u64::MAX - 1), max));
        assert!(record_removable(max, max));
        // One second earlier, times within the skew of the top are live.
        assert_eq!(passed_bound(t(u64::MAX - 1)), Some(t(u64::MAX - 301)));
        assert!(is_live(t(u64::MAX - 300), t(u64::MAX - 1)));
        assert!(!is_live(t(u64::MAX - 301), t(u64::MAX - 1)));
        assert_eq!(passed_bound(t(299)), None);
        assert_eq!(passed_bound(t(300)), Some(t(0)));
    }

    #[test]
    fn the_delist_alert_comes_after_half_an_hour() {
        assert!(!delist_feed_stale(t(1000), t(2799)));
        assert!(delist_feed_stale(t(1000), t(2800)));
        assert!(!delist_feed_stale(UnixTime::NEVER, t(u64::MAX - 1)));
        assert!(delist_feed_stale(UnixTime::NEVER, UnixTime::NEVER));
    }

    proptest! {
        /// No sequence of raises moves a retain until earlier, and the
        /// result is the latest of everything raised to.
        #[test]
        fn raises_never_decrease(raises in proptest::collection::vec(any::<u64>(), 1..32)) {
            let mut current = None;
            for &to in &raises {
                let next = raise(current, t(to));
                if let Some(before) = current {
                    prop_assert!(next >= before);
                }
                prop_assert!(next >= t(to));
                current = Some(next);
            }
            prop_assert_eq!(current, raises.iter().copied().max().map(t));
        }

        /// Liveness is monotone in time: once an object is not live, it is
        /// not live at any later clock reading. With a provider clock that
        /// never goes back, a deletion decision is never undone by time.
        #[test]
        fn liveness_is_monotone(retain in any::<u64>(), a in any::<u64>(), b in any::<u64>()) {
            let (early, late) = if a <= b { (a, b) } else { (b, a) };
            if !is_live(t(retain), t(early)) {
                prop_assert!(!is_live(t(retain), t(late)));
            }
        }

        /// Raising never ends liveness.
        #[test]
        fn raising_keeps_liveness(current in any::<u64>(), to in any::<u64>(), clock in any::<u64>()) {
            if is_live(t(current), t(clock)) {
                prop_assert!(is_live(raise(Some(t(current)), t(to)), t(clock)));
            }
        }

        /// A record is removable exactly when no step can still use it.
        #[test]
        fn removal_is_the_complement_of_the_deadline(expires in any::<u64>(), clock in any::<u64>()) {
            prop_assert_ne!(before_deadline(t(expires), t(clock)), record_removable(t(expires), t(clock)));
        }

        /// The candidate bound selects exactly the objects that are not
        /// live: no live object, and every object that is not live,
        /// including those near the largest value.
        #[test]
        fn the_bound_selects_exactly_the_ended_objects(retain in edge_time(), clock in edge_time()) {
            let selected = passed_bound(t(clock)).is_some_and(|bound| t(retain) <= bound)
                && t(retain) != UnixTime::NEVER;
            prop_assert_eq!(selected, !is_live(t(retain), t(clock)));
        }

        /// The candidate bound selects exactly the removable records.
        #[test]
        fn the_bound_selects_exactly_the_removable_records(expires in edge_time(), clock in edge_time()) {
            let selected = passed_bound(t(clock)).is_some_and(|bound| t(expires) <= bound);
            prop_assert_eq!(selected, record_removable(t(expires), t(clock)));
        }

        /// An upload hold started before the deadline keeps the object live
        /// at every clock reading before the deadline.
        #[test]
        fn upload_hold_outlasts_the_grant(expires in 0u64..u64::MAX / 2, start in 0u64..u64::MAX / 2, offset in 0u64..30_000) {
            prop_assume!(before_deadline(t(expires), t(start)));
            let hold = upload_hold_end(t(start));
            let later = t(start.saturating_add(offset));
            if offset < 21_600 + 300 {
                prop_assert!(is_live(hold, later));
            }
        }
    }
}
