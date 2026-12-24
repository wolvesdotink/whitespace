//! The directory's routes: what each answers, the freshness of its
//! answers at the boundaries, revocations, caching, refusals, and the
//! directory key's window.

mod common;

use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use common::*;
use sqlx::{PgConnection, PgPool};
use ws_core::{ConnectedNodes, LookupFuture, NodeAddress};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_directory::ProviderSetting;
use ws_protocol::directory::{
    HubKeyRole, HubKeyState, SignedProviderEntry, SignedRootKeyStatement,
};
use ws_protocol::identity::DeviceState;
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, Error, KeyId, ProviderId};

#[sqlx::test(migrations = false)]
async fn hub_keys_lists_every_certificate_and_may_be_cached_an_hour(pool: PgPool) {
    let site = Site::start(pool).await;
    let reply = site.get("/directory/hub-keys").await;
    let certificates = reply.list("certificates");
    assert_eq!(certificates.len(), 2);
    assert_eq!(reply.cache_control(), "public, max-age=3600");
    site.get("/directory/hub-keys?x=1")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

#[sqlx::test(migrations = false)]
async fn the_hub_root_key_is_the_key_that_signed_the_certificates(pool: PgPool) {
    let site = Site::start(pool).await;
    let reply = site.get("/directory/hub-root-key").await;
    assert_eq!(
        reply.bytes("root_key"),
        hub_root().verifying_key().as_bytes()
    );
    assert_eq!(reply.cache_control(), "public, max-age=3600");
}

#[sqlx::test(migrations = false)]
async fn a_key_standing_verifies_for_a_viewer_with_only_the_root_key(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;

    let reply = site.standing(&phone).await;
    assert_eq!(reply.cache_control(), "public, max-age=43200");
    let verified = verify_standing(&site, &quill, &reply.bytes("answer"), START)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.account(), quill.id);
    assert_eq!(verified.device_key_id(), phone.key_id());
    assert_eq!(verified.status(), KeyStatus::Active);
    assert_eq!(verified.answered_at(), t(START));
    assert_eq!(site.stored_standings().await, 1);
}

#[sqlx::test(migrations = false)]
async fn an_answer_is_reused_below_21600_seconds_and_signed_again_at_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let first = site.standing(&phone).await.bytes("answer");

    // One second before the refresh age: the same bytes, and a cache may
    // keep them for the rest of the 43200 seconds.
    site.set_clock(START + 21_599).await;
    let reply = site.standing(&phone).await;
    assert_eq!(reply.bytes("answer"), first);
    assert_eq!(reply.cache_control(), "public, max-age=21601");

    // At the refresh age: a new answer, answered now.
    site.set_clock(START + 21_600).await;
    let reply = site.standing(&phone).await;
    let second = reply.bytes("answer");
    assert_ne!(second, first);
    assert_eq!(reply.cache_control(), "public, max-age=43200");
    let verified = verify_standing(&site, &quill, &second, START + 21_600)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.answered_at(), t(START + 21_600));

    // One second after it, the new answer is reused.
    site.set_clock(START + 21_601).await;
    let reply = site.standing(&phone).await;
    assert_eq!(reply.bytes("answer"), second);
    assert_eq!(reply.cache_control(), "public, max-age=43199");
    assert_eq!(site.stored_standings().await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_revocation_replaces_a_fresh_answer_at_once_and_keeps_the_first_r(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let active = site.standing(&phone).await.bytes("answer");

    // R in the same second as the active answer: R == A. The stored answer
    // is fresh, but it no longer matches the records.
    let r = site.revoke(&quill, &phone).await;
    assert_eq!(r, START);
    let reply = site.standing(&phone).await;
    let revoked = reply.bytes("answer");
    assert_ne!(revoked, active);
    let verified = verify_standing(&site, &quill, &revoked, START)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.status(), KeyStatus::RevokedAt(t(START)));

    // A later revocation and a sign-out change nothing: the first R stays,
    // and so does the answer.
    site.set_clock(START + 50).await;
    assert_eq!(site.revoke(&quill, &phone).await, START);
    site.sign_out(&phone).await;
    let reply = site.standing(&phone).await;
    assert_eq!(reply.bytes("answer"), revoked);
}

#[sqlx::test(migrations = false)]
async fn a_sign_out_is_carried_with_its_r(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    site.set_clock(START + 7).await;
    let r = site.sign_out(&phone).await;
    assert_eq!(r, START + 7);
    site.set_clock(START + 9).await;
    let answer = site.standing(&phone).await.bytes("answer");
    let verified = verify_standing(&site, &quill, &answer, START + 9)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.status(), KeyStatus::RevokedAt(t(START + 7)));
    assert_eq!(verified.answered_at(), t(START + 9));
}

#[sqlx::test(migrations = false)]
async fn unknown_and_malformed_keys_get_problems_without_an_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    let unknown = hex(&[0xab; 32]);
    site.get(&format!("/directory/key-standings/{unknown}"))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "unknown_key");
    for bad in [
        unknown.to_uppercase(),
        unknown[..62].to_owned(),
        format!("{unknown}00"),
    ] {
        site.get(&format!("/directory/key-standings/{bad}"))
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    site.get(&format!("/directory/key-standings/{unknown}?a=b"))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    assert_eq!(site.stored_standings().await, 0);
}

#[sqlx::test(migrations = false)]
async fn an_account_lists_the_answers_of_every_device_key(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let laptop = site.device(&quill, 12).await;
    site.set_clock(START + 3).await;
    site.revoke(&quill, &laptop).await;
    let path = format!(
        "/directory/accounts/{}/key-standings",
        hex(quill.id.as_bytes())
    );
    let reply = site.get(&path).await;
    let answers = reply.list("answers");
    assert_eq!(answers.len(), 2);
    let mut viewer = site.viewer(&quill, START + 3).await;
    let ids: Vec<KeyId> = answers
        .iter()
        .map(|bytes| {
            viewer
                .verify_standing(bytes, t(START + 3))
                .unwrap_or_else(|err| panic!("{err}"))
                .device_key_id()
        })
        .collect();
    let mut expected = vec![phone.key_id(), laptop.key_id()];
    expected.sort_unstable();
    assert_eq!(ids, expected);
    assert_eq!(reply.cache_control(), "public, max-age=43200");

    // The single answers are the same bytes.
    assert!(answers.contains(&site.standing(&phone).await.bytes("answer")));

    // An account without devices answers an empty list nobody caches.
    let wren = site.account(2).await;
    let reply = site
        .get(&format!(
            "/directory/accounts/{}/key-standings",
            hex(wren.id.as_bytes())
        ))
        .await;
    assert!(reply.list("answers").is_empty());
    assert_eq!(reply.cache_control(), "no-store");

    site.get(&format!(
        "/directory/accounts/{}/key-standings",
        hex(AccountId::from_bytes([9; 16]).as_bytes())
    ))
    .await
    .assert_refused(StatusCode::NOT_FOUND, "unknown_account");
    site.get("/directory/accounts/xyz/key-standings")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

#[sqlx::test(migrations = false)]
async fn a_root_key_statement_pins_the_recorded_root_key(pool: PgPool) {
    let site = Site::start(pool).await;
    site.set_clock(START + 5).await;
    let quill = site.account(1).await;
    site.set_clock(START + 8).await;
    let path = format!("/directory/accounts/{}/root-key", hex(quill.id.as_bytes()));
    let reply = site.get(&path).await;
    // A shared cache keeps the answer from before a change for 5 minutes only.
    assert_eq!(reply.cache_control(), "public, max-age=43200, s-maxage=300");
    let statement = SignedRootKeyStatement::from_bytes(&reply.bytes("statement"))
        .unwrap_or_else(|err| panic!("{err}"));
    let mut viewer = site.viewer(&quill, START + 8).await;
    let pinned = viewer
        .pin(&quill.id, &statement, &[], t(START + 8))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(pinned.contents().root_key(), quill.root.verifying_key());
    assert_eq!(pinned.contents().recorded_at(), t(START + 5));
    assert_eq!(pinned.contents().answered_at(), t(START + 8));
    assert_eq!(reply.ok()["changes"], serde_json::json!([]));
    // Reused while fresh.
    site.set_clock(START + 9).await;
    assert_eq!(
        site.get(&path).await.bytes("statement"),
        reply.bytes("statement")
    );

    site.get(&format!(
        "/directory/accounts/{}/root-key",
        hex(AccountId::from_bytes([9; 16]).as_bytes())
    ))
    .await
    .assert_refused(StatusCode::NOT_FOUND, "unknown_account");
}

#[sqlx::test(migrations = false)]
async fn a_provider_entry_comes_from_the_settings(pool: PgPool) {
    let identity = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x66; 32]);
    let setting = ProviderSetting::new(
        identity.verifying_key().clone(),
        vec!["https://media.example".to_owned()],
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let provider = setting.provider();
    let site = Site::build(
        pool,
        hub_certificates(DEFAULT_LIFETIME),
        vec![setting],
        |d| d,
    )
    .await;
    let reply = site
        .get(&format!(
            "/directory/providers/{}",
            hex(provider.as_bytes())
        ))
        .await;
    assert_eq!(reply.cache_control(), "public, max-age=43200, s-maxage=300");
    let entry = SignedProviderEntry::from_bytes(&reply.bytes("entry"))
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = site.account(1).await;
    let viewer = site.viewer(&quill, START).await;
    let verified = entry
        .verify(viewer.keyring(), &provider, t(START))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.contents().addresses(), ["https://media.example"]);
    let other = ws_protocol::ProviderId::from_bytes([1; 32]);
    assert_eq!(
        entry.verify(viewer.keyring(), &other, t(START)).err(),
        Some(Error::WrongProvider)
    );

    site.get(&format!("/directory/providers/{}", hex(&[0x01; 32])))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "unknown_provider");
}

/// What the media module would answer about the one node of a test.
#[derive(Clone, Default)]
struct Node(Arc<Mutex<Option<(ProviderId, NodeAddress)>>>);

impl Node {
    fn set(&self, node: Option<(ProviderId, NodeAddress)>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = node;
    }
}

impl ConnectedNodes for Node {
    fn node_address<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        provider: &'a ProviderId,
    ) -> LookupFuture<'a, Option<NodeAddress>> {
        let node = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = node.clone().filter(|(id, _)| id == provider);
        Box::pin(async move { Ok(found.map(|(_, address)| address)) })
    }

    fn uploading_accounts<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// The hub names a connected node by the address its record has at that
/// moment, and stops at once when the record is gone or suspended. What it
/// signed about the node then leaves the database with the next entry it
/// signs after the stored one is too old to serve.
#[sqlx::test(migrations = false)]
async fn a_connected_node_is_named_only_while_its_record_stands(pool: PgPool) {
    let hosted = provider(0x61);
    let node = Node::default();
    let mut site = Site::build(
        pool,
        hub_certificates(DEFAULT_LIFETIME),
        vec![hosted.clone()],
        |d| d,
    )
    .await;
    site.use_nodes(node.clone());
    let quill = site.account(1).await;
    let viewer = site.viewer(&quill, START).await;
    let identity = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x62; 32]);
    let id = ProviderId::of(identity.verifying_key());
    let path = format!("/directory/providers/{}", hex(id.as_bytes()));
    site.get(&path)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "unknown_provider");

    for base_url in ["https://media.home.example", "https://media.away.example"] {
        node.set(Some((
            id,
            NodeAddress {
                identity_key: identity.verifying_key().as_bytes().to_vec(),
                base_url: base_url.to_owned(),
            },
        )));
        let entry = SignedProviderEntry::from_bytes(&site.get(&path).await.bytes("entry"))
            .unwrap_or_else(|err| panic!("{err}"));
        let verified = entry
            .verify(viewer.keyring(), &id, t(START))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(verified.contents().addresses(), [base_url]);
    }

    node.set(None);
    site.get(&path)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "unknown_provider");
    site.set_clock(START + 21_600).await;
    let other = format!("/directory/providers/{}", hex(hosted.provider().as_bytes()));
    assert_eq!(site.get(&other).await.status, StatusCode::OK);
    let stored: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT provider FROM directory.provider_entries")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored, [hosted.provider().as_bytes().to_vec()]);
}

/// A site whose directory key's certificate holds from [`START`] for 100
/// seconds.
async fn short_lived(pool: PgPool) -> Site {
    Site::build(pool, hub_certificates(100), Vec::new(), |d| d).await
}

#[sqlx::test(migrations = false)]
async fn the_hub_signs_up_to_the_last_second_of_the_directory_key(pool: PgPool) {
    let site = short_lived(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;

    site.set_clock(START + 99).await;
    let reply = site.standing(&phone).await;
    let last = reply.bytes("answer");
    let verified = verify_standing(&site, &quill, &last, START + 99)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.answered_at(), t(START + 99));

    // At valid until the hub signs nothing, and serves no stored answer
    // either, although the one of a second ago is fresh: a verifier would
    // refuse it at its valid until plus the skew, unnoticed.
    site.set_clock(START + 100).await;
    site.standing(&phone)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    site.get(&format!(
        "/directory/accounts/{}/root-key",
        hex(quill.id.as_bytes())
    ))
    .await
    .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    site.set_clock(START + 101).await;
    site.standing(&phone)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    // The certificates are still served: they tell verifiers the key's
    // standing.
    assert_eq!(
        site.get("/directory/hub-keys")
            .await
            .list("certificates")
            .len(),
        2
    );
}

/// A retirement of the directory key whose since lies 30 seconds ahead
/// stops the start: a verifier that adds the certificate refuses the
/// key's answers at once, whatever their answered at, so anything the hub
/// signed with it would fail with `wrong_signer`.
#[test]
fn a_retired_directory_key_stops_the_start_whatever_its_since() {
    let active = certificate(
        &DIRECTORY_SEED,
        HubKeyRole::Directory,
        START,
        START + DEFAULT_LIFETIME,
        HubKeyState::Active,
    );
    let retired = certificate(
        &DIRECTORY_SEED,
        HubKeyRole::Directory,
        START,
        START + DEFAULT_LIFETIME,
        HubKeyState::Retired(t(START + 30)),
    );
    let refused = ws_directory::HubKeys::load(
        hub_root().verifying_key(),
        &[active.clone(), retired.clone()],
        &[(HubKeyRole::Directory, &directory_key())],
        t(START),
    );
    assert!(
        matches!(
            refused,
            Err(ws_directory::KeyError::Unusable {
                role: HubKeyRole::Directory,
                why: ws_directory::Unusable::Retired { .. },
                ..
            })
        ),
        "{refused:?}"
    );

    // What the hub would have served: a root key statement signed before
    // the since. A verifier that knows only the active certificate takes
    // it, and one that adds the retirement refuses it.
    let account = AccountId::from_bytes([7; 16]);
    let root = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x21; 32]);
    let statement = ws_protocol::directory::RootKeyStatement::new(
        account,
        root.verifying_key(),
        t(START),
        t(START),
    )
    .and_then(|s| s.sign(&working(&DIRECTORY_SEED)))
    .unwrap_or_else(|err| panic!("{err}"));
    let mut keyring = ws_protocol::directory::HubKeyring::new(hub_root().verifying_key())
        .unwrap_or_else(|err| panic!("{err}"));
    keyring
        .add(&active.bytes, t(START))
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(statement.verify(&keyring, t(START)).is_ok());
    keyring
        .add(&retired.bytes, t(START))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        statement.verify(&keyring, t(START)).err(),
        Some(Error::WrongSigner)
    );
}

#[test]
fn every_directory_route_is_described() {
    let mut registry = ws_core::ModuleRegistry::new();
    registry
        .register(ws_directory::Directory::new())
        .unwrap_or_else(|err| panic!("{err}"));
    let (_, openapi) = registry.router().split_for_parts();
    let doc = serde_json::to_value(&openapi).unwrap_or_else(|err| panic!("{err}"));
    let paths = doc["paths"]
        .as_object()
        .unwrap_or_else(|| panic!("no paths"));
    let mut names: Vec<&str> = paths.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "/directory/accounts/{account}/key-standings",
            "/directory/accounts/{account}/root-key",
            "/directory/hub-keys",
            "/directory/hub-root-key",
            "/directory/key-standings/{key_id}",
            "/directory/providers/{provider_id}",
        ]
    );
    for (path, item) in paths {
        let operation = &item["get"];
        assert_eq!(
            operation["tags"],
            serde_json::json!(["directory"]),
            "{path}"
        );
        assert!(operation["security"].is_null(), "{path} is signed");
        // Every route can answer `busy`, so every 503 declares
        // `Retry-After`.
        let unavailable = &operation["responses"]["503"];
        assert!(
            unavailable["description"]
                .as_str()
                .is_some_and(|d| d.contains("`busy`")),
            "{path}"
        );
        assert!(unavailable["headers"]["Retry-After"].is_object(), "{path}");
    }
    let text = doc.to_string();
    for code in ws_directory::Code::ALL {
        assert!(text.contains(&format!("`{}`", code.as_str())), "{code:?}");
    }
}

/// Every route refuses a query, a bare `?` included, before anything else.
#[sqlx::test(migrations = false)]
async fn every_route_refuses_any_query(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let account = hex(quill.id.as_bytes());
    for path in [
        "/directory/hub-keys".to_owned(),
        "/directory/hub-root-key".to_owned(),
        format!(
            "/directory/key-standings/{}",
            hex(phone.key_id().as_bytes())
        ),
        format!("/directory/accounts/{account}/key-standings"),
        format!("/directory/accounts/{account}/root-key"),
        format!("/directory/providers/{}", hex(&[0x01; 32])),
    ] {
        for query in ["?", "?a=b", "?a"] {
            site.get(&format!("{path}{query}"))
                .await
                .assert_refused(StatusCode::BAD_REQUEST, "malformed");
        }
    }
    assert_eq!(site.stored_standings().await, 0);
}

/// An unknown key and an account without keys need nothing signed, so
/// they are answered after the directory key's certificates ran out too.
#[sqlx::test(migrations = false)]
async fn nothing_to_sign_is_answered_after_the_directory_key_ran_out(pool: PgPool) {
    let site = short_lived(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let empty = site.account(2).await;
    site.set_clock(START + 200).await;

    site.get(&format!("/directory/key-standings/{}", hex(&[0xab; 32])))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "unknown_key");
    let reply = site
        .get(&format!(
            "/directory/accounts/{}/key-standings",
            hex(empty.id.as_bytes())
        ))
        .await;
    assert!(reply.list("answers").is_empty());
    assert_eq!(reply.cache_control(), "no-store");
    site.get(&format!(
        "/directory/accounts/{}/key-standings",
        hex(&[0x77; 16])
    ))
    .await
    .assert_refused(StatusCode::NOT_FOUND, "unknown_account");
    // A key with a record still needs a signed answer.
    site.standing(&phone)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
}

/// The cache lifetime is the smaller of the remaining signing window and
/// 43200 seconds minus the age of the oldest answer.
#[sqlx::test(migrations = false)]
async fn a_cache_keeps_no_answer_past_the_signing_window(pool: PgPool) {
    let site = Site::build(pool, hub_certificates(30_000), Vec::new(), |d| d).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let laptop = site.device(&quill, 12).await;
    let list = format!(
        "/directory/accounts/{}/key-standings",
        hex(quill.id.as_bytes())
    );

    // Far from the end of the window, the age decides.
    assert_eq!(
        site.standing(&phone).await.cache_control(),
        "public, max-age=30000"
    );
    site.set_clock(START + 100).await;
    assert_eq!(
        site.standing(&phone).await.cache_control(),
        "public, max-age=29900"
    );

    // A new answer 1000 seconds before the end: the window decides.
    site.set_clock(START + 29_000).await;
    let fresh = site.standing(&phone).await;
    assert_eq!(fresh.cache_control(), "public, max-age=1000");
    let verified = verify_standing(&site, &quill, &fresh.bytes("answer"), START + 29_000)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.answered_at(), t(START + 29_000));
    // The same answer, reused 500 seconds later.
    site.set_clock(START + 29_500).await;
    let reused = site.standing(&phone).await;
    assert_eq!(reused.bytes("answer"), fresh.bytes("answer"));
    assert_eq!(reused.cache_control(), "public, max-age=500");
    // A list with one reused and one new answer.
    site.set_clock(START + 29_600).await;
    let reply = site.get(&list).await;
    assert_eq!(reply.list("answers").len(), 2);
    assert_eq!(reply.cache_control(), "public, max-age=400");
    // At the last second, one second.
    site.set_clock(START + 29_999).await;
    assert_eq!(
        site.standing(&laptop).await.cache_control(),
        "public, max-age=1"
    );
    let path = format!("/directory/accounts/{}/root-key", hex(quill.id.as_bytes()));
    assert_eq!(site.get(&path).await.cache_control(), "public, max-age=1");
}

/// An account with more keys than one request signs: the first request
/// signs and stores the bound, says `busy`, and the next one finishes.
#[sqlx::test(migrations = false)]
async fn a_large_account_is_answered_over_several_requests(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let count = ws_directory::MAX_SIGNED_PER_REQUEST + 44;
    for i in 0..count {
        let mut seed = [0xd0; 32];
        seed[..2].copy_from_slice(&u16::try_from(i).unwrap_or(0).to_be_bytes());
        site.device_of_seed(&quill, &seed).await;
    }
    let path = format!(
        "/directory/accounts/{}/key-standings",
        hex(quill.id.as_bytes())
    );
    let busy = site.get(&path).await;
    busy.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
    assert_eq!(
        busy.headers
            .get("retry-after")
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );
    assert_eq!(
        site.stored_standings().await,
        i64::try_from(ws_directory::MAX_SIGNED_PER_REQUEST).unwrap_or(0)
    );
    let reply = site.get(&path).await;
    assert_eq!(reply.list("answers").len(), count);
    assert_eq!(
        site.stored_standings().await,
        i64::try_from(count).unwrap_or(0)
    );
}

/// A record from before the identity module checked inner times, whose
/// certificate was issued more than the skew after the hub recorded it,
/// or whose revocation was signed more than the skew after R. A verifier
/// would refuse its answer, so the hub signs none.
#[sqlx::test(migrations = false)]
async fn a_record_a_verifier_would_refuse_is_not_signed(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let early = site
        .device_issued_at(&quill, &[0x21; 32], START + 301)
        .await;
    assert_eq!(
        site.standing(&early).await.status,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    // At the skew it is still in time.
    let edge = site
        .device_issued_at(&quill, &[0x22; 32], START + 300)
        .await;
    assert_eq!(site.standing(&edge).await.status, StatusCode::OK);

    let phone = site.device(&quill, 23).await;
    let envelope =
        ws_protocol::identity::DeviceRevocation::new(quill.id, phone.key_id(), t(START + 301))
            .sign(&quill.root)
            .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query(
        "UPDATE test_identity.devices SET revocation = $2, revoked_at = $3 WHERE key_id = $1",
    )
    .bind(&phone.key_id().as_bytes()[..])
    .bind(envelope.as_bytes())
    .bind(i64::try_from(START).unwrap_or(0))
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        site.standing(&phone).await.status,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(site.stored_standings().await, 1);
}

/// After two root key changes a viewer that pinned the first root key, and
/// one that knows none, take the current one from the hub's answer, although
/// a statement from before the changes was stored a second ago. Both verify
/// the answers of a device that went on, of those that ended, with a change
/// or with a revocation from before it, and of one that signed in between.
#[sqlx::test(migrations = false)]
async fn a_root_key_change_leaves_every_listed_device_verifiable(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let tablet = site.device(&quill, 12).await;
    let laptop = site.device(&quill, 13).await;
    let mut follower = site.viewer(&quill, START).await;

    site.set_clock(START + 1).await;
    site.revoke(&quill, &laptop).await;
    site.set_clock(START + 2).await;
    let listed = [
        (&phone, DeviceState::GoesOn),
        (&tablet, DeviceState::Ended),
        (&laptop, DeviceState::Ended),
    ];
    let first = site.change_root_key(&mut quill, 31, &listed).await;
    let watch = site.device(&quill, 14).await;
    site.set_clock(START + 3).await;
    let listed = [(&phone, DeviceState::GoesOn), (&watch, DeviceState::Ended)];
    let second = site.change_root_key(&mut quill, 32, &listed).await;

    let served = site.pin(&mut follower, &quill, START + 3).await;
    assert_eq!(served.list("changes"), [first.clone(), second.clone()]);
    let mut stranger = site.viewer(&quill, START + 3).await;
    let ended = |at: u64| KeyStatus::RevokedAt(t(START + at));
    for (device, status, revocation) in [
        (&phone, KeyStatus::Active, None),
        (&tablet, ended(2), Some(first)),
        (&laptop, ended(1), None),
        (&watch, ended(3), Some(second)),
    ] {
        let answer = site.standing(device).await.bytes("answer");
        for viewer in [&mut follower, &mut stranger] {
            let verified = viewer
                .verify_standing(&answer, t(START + 3))
                .unwrap_or_else(|err| panic!("{err}"));
            assert_eq!(verified.status(), status);
            if let Some(change) = &revocation {
                let carried = verified.contents().revocation().map(|(_, r)| r.as_bytes());
                assert_eq!(carried, Some(change.as_slice()));
            }
        }
    }
}

/// A device key that a root key change does not list gets no answer, also
/// if it was revoked before and its answer of a second ago is stored, while
/// the account's other keys are answered as before.
#[sqlx::test(migrations = false)]
async fn a_key_a_root_key_change_leaves_out_gets_no_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let revoked = site.device(&quill, 12).await;
    let active = site.device(&quill, 13).await;
    site.revoke(&quill, &revoked).await;
    let path = format!(
        "/directory/accounts/{}/key-standings",
        hex(quill.id.as_bytes())
    );
    assert_eq!(site.get(&path).await.list("answers").len(), 3);
    let kept = site.standing(&phone).await.bytes("answer");

    site.set_clock(START + 1).await;
    site.change_root_key(&mut quill, 31, &[(&phone, DeviceState::GoesOn)])
        .await;
    for device in [&revoked, &active] {
        site.standing(device)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "unknown_key");
    }
    assert_eq!(site.get(&path).await.list("answers"), [kept]);
}

fn provider(seed: u8) -> ProviderSetting {
    let identity = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32]);
    ProviderSetting::new(
        identity.verifying_key().clone(),
        vec![format!("https://media{seed}.example")],
    )
    .unwrap_or_else(|err| panic!("{err}"))
}

/// The process with the most recently activated configuration serves.
/// Requests to the older process that reach the configuration check return
/// 503 `hub_key_unusable`.
#[sqlx::test(migrations = false)]
async fn a_new_configuration_stops_the_old_one_from_serving(pool: PgPool) {
    let (first, second) = (provider(0x61), provider(0x62));
    let removed = first.provider();
    let old = Site::build(
        pool.clone(),
        hub_certificates(DEFAULT_LIFETIME),
        vec![first.clone(), second.clone()],
        |d| d,
    )
    .await;
    let quill = old.account(1).await;
    let phone = old.device(&quill, 11).await;
    assert_eq!(old.standing(&phone).await.status, StatusCode::OK);
    let entry = format!("/directory/providers/{}", hex(removed.as_bytes()));
    assert_eq!(old.get(&entry).await.status, StatusCode::OK);

    // The new configuration drops the first provider.
    let new = Site::build(
        pool,
        hub_certificates(DEFAULT_LIFETIME),
        vec![second],
        |d| d,
    )
    .await;
    for path in [
        format!(
            "/directory/key-standings/{}",
            hex(phone.key_id().as_bytes())
        ),
        format!(
            "/directory/accounts/{}/key-standings",
            hex(quill.id.as_bytes())
        ),
        format!("/directory/accounts/{}/root-key", hex(quill.id.as_bytes())),
        entry.clone(),
        "/directory/hub-keys".to_owned(),
        "/directory/hub-root-key".to_owned(),
        // A provider the old process does not answer for: its settings
        // are not the active ones, so it does not say "unknown" either.
        format!("/directory/providers/{}", hex(&[0x01; 32])),
    ] {
        old.get(&path)
            .await
            .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    }
    assert_eq!(new.standing(&phone).await.status, StatusCode::OK);
    new.get(&entry)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "unknown_provider");
}
