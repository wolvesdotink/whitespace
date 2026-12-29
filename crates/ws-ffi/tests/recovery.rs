//! The way back by mail: what a root key says of the address of its account,
//! a new root key that takes over, and what others are told before they take
//! it.

mod support;

use support::{ACCOUNT_ROOT, Fixture, NOW, stored_root_key};
use ws_ffi::{ErrorCode, NewRecoveryConsent, RecoveryConsent, RootKey, ViewerState};

const ADDRESS: &str = "Erika.Mustermann@Example.org";

fn code<T: core::fmt::Debug>(result: ws_ffi::Result<T>) -> ErrorCode {
    result.unwrap_err().code()
}

/// An account whose root key gives way to `successor`, and somebody who pinned
/// the first one.
struct Account {
    f: Fixture,
    root: RootKey,
    successor: RootKey,
    viewer: ViewerState,
}

impl Account {
    fn new() -> Self {
        let f = Fixture::build();
        let root = RootKey::restore(&stored_root_key(ACCOUNT_ROOT)).unwrap();
        let successor = RootKey::restore(&f.successor_root_key).unwrap();
        let a = Self {
            viewer: ViewerState::new(&f.hub_root_key).unwrap(),
            f,
            root,
            successor,
        };
        a.certify(&a.viewer);
        a.viewer
            .pin_own_root_key(a.id(), &a.root.verifying_key())
            .unwrap();
        a
    }

    fn certify(&self, viewer: &ViewerState) {
        for certificate in &self.f.hub_key_certificates {
            viewer.add_hub_key_certificate(certificate, NOW).unwrap();
        }
    }

    fn id(&self) -> &[u8] {
        self.f.account.as_bytes()
    }

    fn none(&self) -> RecoveryConsent {
        RecoveryConsent::none(self.id(), &self.f.hub_root_key).unwrap()
    }

    fn sign(
        &self,
        before: &RecoveryConsent,
        address: Option<&str>,
        back: bool,
    ) -> NewRecoveryConsent {
        let address = address.map(str::to_owned);
        self.root
            .sign_recovery_consent(before, address, back, NOW)
            .unwrap()
    }

    fn read(&self, envelope: &[u8], newest: Option<&[u8]>) -> ws_ffi::Result<RecoveryConsent> {
        let newest = newest.map(<[u8]>::to_vec);
        self.viewer
            .verify_recovery_consent(self.id(), envelope, newest, NOW)
    }

    fn recover(&self, consent: &[u8]) -> ws_ffi::Result<Vec<u8>> {
        let (hub, old) = (&self.f.hub_root_key, self.root.verifying_key());
        let ended = vec![self.f.active.device_key_id.as_bytes().to_vec()];
        self.successor
            .recover(self.id(), hub, &old, None, ended, consent, NOW - 60)
    }
}

#[test]
fn a_consent_follows_the_one_before_through_all_three_states() {
    let a = Account::new();
    let (none, notices) = (a.none(), Some(ADDRESS));
    let open = a.sign(&none, notices, true);
    let first = a.read(&open.envelope, None).unwrap();
    assert!(first.has_address() && first.way_back());

    // The hub hands out the address with the salt.
    let salt = open.salt.unwrap();
    assert!(first.is_for(ADDRESS, &salt));
    assert!(!first.is_for("erika.mustermann@example.org", &salt));
    assert!(!first.is_for(ADDRESS, &[0; 32]));

    let off = a.sign(&first, notices, false);
    assert_ne!(off.salt.as_deref(), Some(&salt[..]));
    let second = a.read(&off.envelope, Some(&open.envelope)).unwrap();
    assert!(second.has_address() && !second.way_back());
    let gone = a.sign(&second, None, false);
    assert_eq!(gone.salt, None);
    let third = a.read(&gone.envelope, Some(&off.envelope)).unwrap();
    assert!(!third.has_address() && !third.way_back());
    assert!(!third.is_for(ADDRESS, &salt));

    for older in [&open.envelope, &off.envelope] {
        let read = a.read(older, Some(&gone.envelope));
        assert_eq!(code(read), ErrorCode::BrokenChain);
    }
    let nowhere = a.root.sign_recovery_consent(&third, None, true, NOW);
    assert_eq!(code(nowhere), ErrorCode::InvalidInput);
}

#[test]
fn a_new_root_key_says_it_anew_and_counts_from_the_start() {
    let a = Account::new();
    let open = a.sign(&a.none(), Some(ADDRESS), true);
    let before = a.read(&open.envelope, None).unwrap();
    let address = Some(ADDRESS.to_owned());
    let along = a
        .successor
        .sign_recovery_consent(&before, address, true, NOW)
        .unwrap();
    // The old root key is still the pinned one.
    assert_eq!(code(a.read(&along.envelope, None)), ErrorCode::WrongSigner);

    let viewer = ViewerState::new(&a.f.hub_root_key).unwrap();
    let key = a.successor.verifying_key();
    viewer.pin_own_root_key(a.id(), &key).unwrap();
    let read = |envelope: &[u8], newest: &[u8]| {
        viewer.verify_recovery_consent(a.id(), envelope, Some(newest.to_vec()), NOW)
    };
    assert!(read(&along.envelope, &open.envelope).unwrap().way_back());
    let old = read(&open.envelope, &along.envelope);
    assert_eq!(code(old), ErrorCode::WrongSigner);

    // The first of a root key has number 1, whatever the old one had: another
    // first one has the same, and neither takes the place of the other.
    let other = a
        .successor
        .sign_recovery_consent(&a.none(), None, false, NOW)
        .unwrap();
    let after = read(&along.envelope, &other.envelope);
    assert_eq!(code(after), ErrorCode::BrokenChain);
}

#[test]
fn somebody_is_told_of_a_way_back_before_the_pin_follows_it() {
    let a = Account::new();
    let consent = a.sign(&a.none(), Some(ADDRESS), true);
    let recovery = a.recover(&consent.envelope).unwrap();
    let statement = &a.f.successor_statement;
    let served = || vec![recovery.clone()];
    let old = a.root.verifying_key();
    let stranger = ViewerState::new(&a.f.hub_root_key).unwrap();
    a.certify(&stranger);
    for (viewer, pinned) in [(&a.viewer, Some(old)), (&stranger, None)] {
        let silent = viewer.pin_root_key(a.id(), statement, served(), NOW);
        assert_eq!(code(silent), ErrorCode::RootKeyRecovered);
        let found = viewer.recovery(a.id(), statement, served(), NOW).unwrap();
        let found = found.unwrap();
        assert_eq!(found.root_key(), a.successor.verifying_key());
        assert_eq!(found.recovered_at(), NOW - 60);
        // Looking takes nothing.
        assert_eq!(viewer.pinned_root_key(a.id()).unwrap(), pinned);
        assert_eq!(viewer.recovered_at(a.id()).unwrap(), None);

        viewer.take_recovery(&found, NOW).unwrap();
        // Nobody is asked twice, also after a restart.
        let stored = viewer.export_for_device_storage();
        let viewer = ViewerState::restore(&a.f.hub_root_key, &stored, NOW).unwrap();
        let again = viewer.recovery(a.id(), statement, served(), NOW).unwrap();
        assert!(again.is_none());
        viewer
            .pin_root_key(a.id(), statement, served(), NOW)
            .unwrap();
        assert_eq!(viewer.recovered_at(a.id()).unwrap(), Some(NOW - 60));
        assert_eq!(viewer.lost_key_replaced_at(a.id()).unwrap(), None);
    }
}

#[test]
fn a_way_back_is_checked_again_when_it_is_taken_and_later_changes_keep_it() {
    let a = Account::new();
    let consent = a.sign(&a.none(), Some(ADDRESS), true);
    let first = a.recover(&consent.envelope).unwrap();
    let last = RootKey::restore(&a.f.last_root_key).unwrap();
    let (hub, second, by_mail) = (
        &a.f.hub_root_key,
        a.successor.verifying_key(),
        Some(first.clone()),
    );
    let consent = a
        .successor
        .sign_recovery_consent(&a.none(), Some(ADDRESS.to_owned()), true, NOW)
        .unwrap();
    let devices = || vec![vec![7; 32]];
    // The next change names the way back as the one before it, and so does
    // another way back.
    let planned = a
        .successor
        .change(a.id(), hub, &last, by_mail.clone(), devices(), vec![], NOW)
        .unwrap();
    let again = last
        .recover(
            a.id(),
            hub,
            &second,
            by_mail,
            devices(),
            &consent.envelope,
            NOW,
        )
        .unwrap();

    let look = |viewer: &ViewerState, statement: &[u8], changes: &[&Vec<u8>]| {
        let changes = changes.iter().map(|change| change.to_vec()).collect();
        let found = viewer.recovery(a.id(), statement, changes, NOW);
        found.unwrap().unwrap()
    };
    let first_seen = || {
        let viewer = ViewerState::new(hub).unwrap();
        a.certify(&viewer);
        let root = a.root.verifying_key();
        viewer.pin_own_root_key(a.id(), &root).unwrap();
        let found = look(&viewer, &a.f.successor_statement, &[&first]);
        (viewer, found)
    };
    for (next, at) in [(&planned, NOW - 60), (&again, NOW)] {
        let (viewer, early) = first_seen();
        let whole = look(&viewer, &a.f.last_statement, &[&first, next]);
        assert_eq!(whole.root_key(), last.verifying_key());
        assert_eq!(whole.recovered_at(), at);
        viewer.take_recovery(&whole, NOW).unwrap();
        assert_eq!(viewer.recovered_at(a.id()).unwrap(), Some(at));

        // The pin went on since `early` was found: its statement is no news.
        let behind = viewer.take_recovery(&early, NOW);
        assert_eq!(code(behind), ErrorCode::Expired);
        let pinned = viewer.pinned_root_key(a.id()).unwrap();
        assert_eq!(pinned, Some(last.verifying_key()));
    }
    let (viewer, early) = first_seen();
    let late = viewer.take_recovery(&early, NOW + 30 * 86_400);
    assert_eq!(code(late), ErrorCode::Expired);
}

#[test]
fn a_recovery_is_signed_only_with_a_way_back_that_the_old_root_key_opened() {
    let a = Account::new();
    let off = a.sign(&a.none(), Some(ADDRESS), false);
    assert_eq!(code(a.recover(&off.envelope)), ErrorCode::Malformed);
    let address = Some(ADDRESS.to_owned());
    let own = a
        .successor
        .sign_recovery_consent(&a.none(), address, true, NOW)
        .unwrap();
    assert_eq!(code(a.recover(&own.envelope)), ErrorCode::WrongSigner);
}
