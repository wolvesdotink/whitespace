//! The directory's routes: what each answers, the freshness of its
//! answers at the boundaries, revocations, caching, refusals, and the
//! directory key's window.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_directory::ProviderSetting;
use ws_protocol::directory::{
    HubKeyRole, HubKeyState, SignedProviderEntry, SignedRootKeyStatement,
};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, Error, KeyId};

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
    assert_eq!(reply.cache_control(), "public, max-age=43200");
    let statement = SignedRootKeyStatement::from_bytes(&reply.bytes("statement"))
        .unwrap_or_else(|err| panic!("{err}"));
    let mut viewer = site.viewer(&quill, START + 8).await;
    let pinned = viewer
        .pin(&quill.id, &statement, t(START + 8))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(pinned.contents().root_key(), quill.root.verifying_key());
    assert_eq!(pinned.contents().recorded_at(), t(START + 5));
    assert_eq!(pinned.contents().answered_at(), t(START + 8));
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
    let site = Site::build(pool, hub_keys(DEFAULT_LIFETIME), vec![setting], |d| d).await;
    let reply = site
        .get(&format!(
            "/directory/providers/{}",
            hex(provider.as_bytes())
        ))
        .await;
    assert_eq!(reply.cache_control(), "public, max-age=43200");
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

/// A site whose directory key's certificate holds from [`START`] for 100
/// seconds.
async fn short_lived(pool: PgPool) -> Site {
    Site::build(pool, hub_keys(100), Vec::new(), |d| d).await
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
fn every_route_is_described() {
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
    }
    let text = doc.to_string();
    for code in ws_directory::Code::ALL {
        assert!(text.contains(&format!("`{}`", code.as_str())), "{code:?}");
    }
}
