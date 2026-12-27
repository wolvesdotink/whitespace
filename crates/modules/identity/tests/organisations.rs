//! The accounts of organisations: what gives one a voice key, what the hub
//! refuses to one, and how one ends.

use crate::common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::*;
use sqlx::{PgPool, Postgres, Transaction};
use ws_core::{
    AccountCount, AccountStanding, AccountSuspension, ActingRole, ActsFor, Caller, KeyDirectory,
    KeyRecords, LookupFuture, OrganisationAccounts, OrganisationMember, Problem, Standing,
};
use ws_crypto::SigningKey;
use ws_identity::{IdentityDirectory, operator};
use ws_protocol::{AccountId, UnixTime};

const ORGANISATION: AccountId = AccountId::from_bytes([0x5a; 16]);

/// The owners of [`ORGANISATION`], as the organisations module answers.
#[derive(Clone, Default)]
struct Owners(Arc<Mutex<HashSet<AccountId>>>);

impl ActsFor for Owners {
    fn holds_role<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool> {
        self.acts_for(conn, person, organisation, role)
    }

    fn acts_for<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool> {
        let owner = self.0.lock().unwrap().contains(person);
        Box::pin(
            async move { Ok(owner && *organisation == ORGANISATION && role == ActingRole::Owner) },
        )
    }

    fn holders<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        _organisation: &'a AccountId,
        _role: ActingRole,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let owners = self.0.lock().unwrap().iter().copied().collect();
        Box::pin(async move { Ok(owners) })
    }

    fn members<'a>(
        &'a self,
        _: &'a mut sqlx::PgConnection,
        _: &'a AccountId,
    ) -> LookupFuture<'a, Vec<OrganisationMember>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// A hub, an owner with an account, and an organisation without one yet,
/// whose first voice key is `device`.
struct Site {
    hub: Hub,
    directory: IdentityDirectory,
    owners: Owners,
    owner: Account,
    organisation: Account,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        let owners = Owners::default();
        let hub = Hub::start(pool).await.acting(owners.clone());
        let owner = hub.create_account().await;
        owners.0.lock().unwrap().insert(owner.id);
        Self {
            directory: IdentityDirectory::with_clock(hub.clock.clone()),
            owners,
            owner,
            organisation: Account {
                id: ORGANISATION,
                root: root_key(),
                device: device_key(),
            },
            hub,
        }
    }

    /// A site whose organisation has an account.
    async fn with_account(pool: PgPool) -> Self {
        let site = Self::start(pool).await;
        site.reserve().await.unwrap();
        let enrolled = site.enrol(&site.organisation.device).await;
        enrolled.assert_status(StatusCode::CREATED);
        site
    }

    /// The owner, on the device that created their account.
    fn asking(&self) -> Caller {
        Caller::new(self.owner.id, key_id(&self.owner.device))
    }

    async fn begin(&self) -> Transaction<'static, Postgres> {
        ws_core::begin_write(&self.hub.pool).await.unwrap()
    }

    async fn reserve(&self) -> Result<UnixTime, Problem> {
        let mut tx = self.begin().await;
        let Account { root, device, .. } = &self.organisation;
        let (root, key) = (root.verifying_key().as_bytes(), key_id(device));
        let accounts = &self.directory;
        let ends = accounts
            .reserve(&mut tx, &ORGANISATION, root, key, &self.asking())
            .await?;
        tx.commit().await.unwrap();
        Ok(ends)
    }

    async fn approve(&self, key: &SigningKey, replaces: &SigningKey) -> Result<(), Problem> {
        let mut tx = self.begin().await;
        let (key, replaces) = (key_id(key), key_id(replaces));
        let accounts = &self.directory;
        accounts
            .approve(&mut tx, &ORGANISATION, key, replaces, &self.asking())
            .await?;
        tx.commit().await.unwrap();
        Ok(())
    }

    async fn revoke(&self, key: &SigningKey) -> Result<UnixTime, Problem> {
        let mut tx = self.begin().await;
        let root = &self.organisation.root;
        let envelope = revocation(root, ORGANISATION, key_id(key), self.hub.now());
        let accounts = &self.directory;
        let at = accounts.revoke(&mut tx, &ORGANISATION, &envelope).await?;
        tx.commit().await.unwrap();
        Ok(at)
    }

    async fn end(&self) {
        let mut tx = self.begin().await;
        self.directory.end(&mut tx, &ORGANISATION).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// `key` asks to be a voice key, with a certificate signed now.
    async fn enrol(&self, key: &SigningKey) -> Reply {
        let organisation = &self.organisation;
        let certificate = certificate(&organisation.root, ORGANISATION, key, self.hub.now());
        self.hub
            .add_certificate(organisation, &certificate, key)
            .await
    }

    async fn standing(&self) -> Standing {
        let mut tx = self.begin().await;
        let standings = self.directory.lock_standing(&mut tx, &[ORGANISATION]);
        standings.await.unwrap()[0]
    }

    /// How many events of `topic` name the organisation.
    async fn events(&self, topic: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM ws_core.events
             WHERE topic = $1 AND payload->>'account' = $2",
        )
        .bind(topic)
        .bind(hex(ORGANISATION.as_bytes()))
        .fetch_one(&self.hub.pool)
        .await
        .unwrap()
    }
}

fn code(result: Result<impl std::fmt::Debug, Problem>) -> String {
    let problem = serde_json::to_value(result.unwrap_err()).unwrap();
    problem["code"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn a_voice_key_makes_an_account_that_readers_can_verify_and_that_is_no_person(pool: PgPool) {
    let site = Site::with_account(pool.clone()).await;
    let (hub, directory) = (&site.hub, &site.directory);
    let Account { root, device, .. } = &site.organisation;
    let mut conn = pool.acquire().await.unwrap();

    let root_key = directory.root_key(&mut conn, &ORGANISATION).await.unwrap();
    let root_key = root_key.unwrap();
    assert_eq!(root_key.root_key, root.verifying_key().as_bytes());
    assert_eq!(root_key.recorded_at.as_secs(), T0);
    let key = directory.lock_device_key(&mut conn, &key_id(device)).await;
    assert_eq!(key.unwrap().unwrap().account, ORGANISATION);

    assert_eq!(site.standing().await, Standing::Organisation);
    assert_eq!(directory.count_accounts(&mut conn).await.unwrap(), 1);
    let both = [site.owner.id, ORGANISATION];
    let people = directory.count_among(&mut conn, &both).await;
    assert_eq!(people.unwrap(), 1);
    let people = directory.count_among(&mut conn, &[ORGANISATION]).await;
    assert_eq!(people.unwrap(), 0);
    let suspended = directory.suspend(&mut conn, &ORGANISATION, [1; 16], None);
    assert!(!suspended.await.unwrap());
    let recorded = operator::recorded_at(&pool, &ORGANISATION).await;
    assert_eq!(recorded.unwrap(), None);
    let erased = operator::delete_unsigned(&pool, &ORGANISATION).await;
    assert!(erased.unwrap().is_none());
    let lookup = serde_json::json!({"root_key": b64(root.verifying_key().as_bytes())});
    let found = hub.post("/identity/account-lookups", lookup).await;
    found.assert_refused(StatusCode::NOT_FOUND, "unknown_account");
    assert_eq!(code(site.reserve().await), "account_exists");
}

#[sqlx::test(migrations = false)]
async fn a_voice_key_signs_nothing_but_its_enrolment(pool: PgPool) {
    let site = Site::with_account(pool).await;
    let (hub, organisation) = (&site.hub, &site.organisation);
    let voice_key = &organisation.device;
    let wrong = "wrong_signer";
    let read = hub.read_keys(organisation, voice_key).await;
    read.assert_refused(StatusCode::UNAUTHORIZED, wrong);
    let deleted = hub.delete_account(organisation).await;
    deleted.assert_refused(StatusCode::UNAUTHORIZED, wrong);
    let sign_out = sign_out(voice_key, ORGANISATION, hub.now());
    let signed_out = hub.sign_out(organisation, &sign_out).await;
    signed_out.assert_refused(StatusCode::NOT_FOUND, "unknown_account");
    // The app sends the enrolment again if it got no answer.
    site.enrol(voice_key).await.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_voice_key_enrols_only_while_the_approval_of_an_owner_holds(pool: PgPool) {
    let site = Site::start(pool).await;
    let voice_key = &site.organisation.device;
    let refused = async |key: &SigningKey, code: &str, status| {
        site.enrol(key).await.assert_refused(status, code);
        assert_eq!(site.standing().await, Standing::Unknown);
    };
    refused(voice_key, "unknown_account", StatusCode::NOT_FOUND).await;

    let (mut tx, key) = (site.begin().await, key_id(voice_key));
    let root = voice_key.verifying_key().as_bytes();
    let (accounts, owner) = (&site.directory, site.asking());
    let device_as_root = accounts.reserve(&mut tx, &ORGANISATION, root, key, &owner);
    let problem = device_as_root.await.unwrap_err();
    assert_eq!(problem.code(), Some("unsupported_algorithm"));
    drop(tx);
    let ends = site.reserve().await.unwrap().as_secs();
    refused(&device_key(), "not_approved", StatusCode::FORBIDDEN).await;
    let owners = std::mem::take(&mut *site.owners.0.lock().unwrap());
    refused(voice_key, "not_approved", StatusCode::FORBIDDEN).await;
    *site.owners.0.lock().unwrap() = owners;
    site.hub.clock.set(ends + 1);
    refused(voice_key, "not_approved", StatusCode::FORBIDDEN).await;

    let ends = site.reserve().await.unwrap().as_secs();
    site.hub.clock.set(ends);
    let enrolled = site.enrol(voice_key).await;
    enrolled.assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn the_owner_who_rotates_second_starts_again(pool: PgPool) {
    let site = Site::with_account(pool).await;
    let first = &site.organisation.device;
    let (second, third) = (device_key(), device_key());
    assert_eq!(code(site.revoke(first).await), "last_voice_key");

    site.approve(&second, first).await.unwrap();
    site.enrol(&second).await.assert_status(StatusCode::CREATED);
    let late = site.approve(&third, first).await;
    assert_eq!(code(late), "voice_key_replaced");
    assert_eq!(code(site.revoke(&second).await), "last_voice_key");
    assert_eq!(code(site.revoke(&site.owner.device).await), "wrong_account");

    let revoked_at = site.revoke(first).await.unwrap();
    site.hub.clock.advance(5);
    assert_eq!(site.revoke(first).await.unwrap(), revoked_at);
    assert_eq!(site.events("identity.device_revoked").await, 1);
    // A revoked key never acts again, also with an approval.
    site.approve(first, &second).await.unwrap();
    let enrolled = site.enrol(first).await;
    enrolled.assert_refused(StatusCode::CONFLICT, "revoked");
}

#[sqlx::test(migrations = false)]
async fn an_organisation_ends_once_and_its_id_and_keys_never_come_back(pool: PgPool) {
    let site = Site::with_account(pool).await;
    site.end().await;
    site.end().await;
    assert_eq!(site.standing().await, Standing::Deleted);
    assert_eq!(site.events("identity.account_deleted").await, 1);
    assert_eq!(code(site.reserve().await), "account_deleted");
    let (voice_key, owner) = (&site.organisation.device, &site.owner);
    let certificate = certificate(&owner.root, owner.id, voice_key, T0);
    let person = site.hub.add_certificate(owner, &certificate, voice_key);
    person.await.assert_refused(StatusCode::CONFLICT, "revoked");
}

#[sqlx::test(migrations = false)]
async fn an_enrolment_beside_the_end_of_its_organisation_finds_it_ended(pool: PgPool) {
    let site = Arc::new(Site::start(pool).await);
    site.reserve().await.unwrap();
    let mut tx = site.begin().await;
    let locked = site.directory.lock_organisation(&mut tx, &ORGANISATION);
    locked.await.unwrap();
    let enrolling = tokio::spawn({
        let site = site.clone();
        async move { site.enrol(&site.organisation.device).await }
    });
    site.hub.wait_for_lock_waiters(1).await;
    site.directory.end(&mut tx, &ORGANISATION).await.unwrap();
    tx.commit().await.unwrap();
    let enrolled = enrolling.await.unwrap();
    enrolled.assert_refused(StatusCode::GONE, "account_deleted");
    assert_eq!(site.standing().await, Standing::Deleted);
}

#[sqlx::test(migrations = false)]
async fn an_approval_goes_with_the_account_of_the_owner_who_gave_it(pool: PgPool) {
    let site = Site::start(pool).await;
    site.reserve().await.unwrap();
    let deleted = site.hub.delete_account(&site.owner).await;
    deleted.assert_status(StatusCode::ACCEPTED);
    let enrolled = site.enrol(&site.organisation.device).await;
    enrolled.assert_refused(StatusCode::NOT_FOUND, "unknown_account");
}

#[sqlx::test(migrations = false)]
async fn an_approval_ends_with_the_device_that_gave_it(pool: PgPool) {
    let site = Site::start(pool).await;
    site.reserve().await.unwrap();
    let device = sign_out(&site.owner.device, site.owner.id, site.hub.now());
    let signed_out = site.hub.sign_out(&site.owner, &device).await;
    signed_out.assert_status(StatusCode::CREATED);
    let enrolled = site.enrol(&site.organisation.device).await;
    enrolled.assert_refused(StatusCode::FORBIDDEN, "not_approved");
}
