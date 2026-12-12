//! A clock that never goes back.

use crate::UnixTime;

/// The current time for protocol checks: the system time, but never
/// earlier than any time this floor has handed out before.
///
/// Every `now` argument in this crate means the time a caller reads from a
/// floor like this one, not the raw system time. A viewer that passes the
/// raw system time would verify an expired story again after its clock
/// went back, and a replay of the story or of its derivations would then
/// show it once more. Section 13 of `docs/protocol/storage.md` requires
/// the floor for viewers, and the provider clock of section 10.3 is the
/// same rule.
///
/// A viewer keeps two such floors. The storage time floor of storage
/// section 13 serves checks outside post verification, and an app may
/// lower it after the user confirms the system clock. The directory time
/// floor of directory section 1 is never lowered, and every check that is
/// part of verifying a post, the manifest checks included, takes one
/// reading of it (posts section 11).
///
/// Expiry stays in force among the checks that read one floor, while
/// that floor remains nondecreasing: a storage floor that the app lowers
/// can find a manifest unexpired again. With two
/// floors, a manifest can be expired by one and not yet by the other: a
/// post check can report it expired while a later standalone manifest
/// check accepts it, until the storage floor reaches the deadline too. A
/// caller may keep one shared floor for both kinds of check, which
/// removes that difference; it then never lowers that floor.
///
/// The floor only works if it survives restarts. The caller loads the
/// stored value with [`TimeFloor::new`], calls [`TimeFloor::now`] with the
/// system time, and stores [`TimeFloor::value`] durably before it acts on
/// the time it got.
///
/// ```
/// use ws_protocol::{TimeFloor, UnixTime};
///
/// let mut floor = TimeFloor::new(UnixTime::from_secs(0));
/// assert_eq!(floor.now(UnixTime::from_secs(2_000)), UnixTime::from_secs(2_000));
/// // The system clock went back. The floor did not.
/// assert_eq!(floor.now(UnixTime::from_secs(1_000)), UnixTime::from_secs(2_000));
/// assert_eq!(floor.value(), UnixTime::from_secs(2_000));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeFloor {
    floor: UnixTime,
}

impl TimeFloor {
    /// A floor that starts at `stored`, the value the caller stored last,
    /// or [`UnixTime::from_secs(0)`](UnixTime::from_secs) on first use.
    pub const fn new(stored: UnixTime) -> Self {
        Self { floor: stored }
    }

    /// The current time: the later of `system` and the floor. The floor
    /// moves up to it. Store [`value`](Self::value) durably before acting
    /// on the result.
    pub fn now(&mut self, system: UnixTime) -> UnixTime {
        if system > self.floor {
            self.floor = system;
        }
        self.floor
    }

    /// The floor, to store.
    pub const fn value(self) -> UnixTime {
        self.floor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_goes_back() {
        let mut floor = TimeFloor::new(UnixTime::from_secs(500));
        assert_eq!(
            floor.now(UnixTime::from_secs(100)),
            UnixTime::from_secs(500)
        );
        assert_eq!(
            floor.now(UnixTime::from_secs(900)),
            UnixTime::from_secs(900)
        );
        assert_eq!(
            floor.now(UnixTime::from_secs(800)),
            UnixTime::from_secs(900)
        );
        assert_eq!(floor.value(), UnixTime::from_secs(900));
        let mut restored = TimeFloor::new(floor.value());
        assert_eq!(
            restored.now(UnixTime::from_secs(0)),
            UnixTime::from_secs(900)
        );
    }
}
