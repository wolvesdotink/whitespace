//! The time rules of sections 10.3, 10.4 and 13, as pure functions.
//!
//! The state store applies these under its locks. Keeping them here, free
//! of I/O, lets the property tests check them over the whole range of
//! times, including the largest `u64`.

use ws_protocol::UnixTime;
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, UPLOAD_HOLD_SECS};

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

/// The retain until after raising `current` to `to`, section 10.4. A
/// retain until only moves later. `None` means that the content id has no
/// retain until yet, which the raise creates.
pub fn raise(current: Option<UnixTime>, to: UnixTime) -> UnixTime {
    match current {
        Some(current) if current >= to => current,
        _ => to,
    }
}

/// The end of the upload hold that starts at `clock`, section 10.4.
pub fn upload_hold_end(clock: UnixTime) -> UnixTime {
    clock.saturating_add(UPLOAD_HOLD_SECS)
}

/// The latest value of the provider clock for which every object whose
/// retain until is at most this value is no longer live, or `None` if no
/// such value exists yet. The state store uses it to find candidates for
/// the deletion decision. The decision itself checks [`is_live`] again.
pub fn expired_bound(clock: UnixTime) -> Option<UnixTime> {
    clock
        .as_secs()
        .checked_sub(MAX_CLOCK_SKEW_SECS)
        .map(UnixTime::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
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
        assert_eq!(upload_hold_end(t(u64::MAX - 5)), UnixTime::NEVER);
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

        /// The candidate bound never selects a live object.
        #[test]
        fn expired_bound_selects_only_dead_objects(retain in any::<u64>(), clock in any::<u64>()) {
            if let Some(bound) = expired_bound(t(clock))
                && t(retain) <= bound
                && t(retain) != UnixTime::NEVER
            {
                prop_assert!(!is_live(t(retain), t(clock)));
            }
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
