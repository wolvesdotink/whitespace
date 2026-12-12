//! The client core, `ws-ffi`, against the real hub: the production
//! registry, the identity module's verifier, its routes and the posts
//! module. Every body and signature here comes from `ws-ffi` and nothing
//! else, and the hub's own checks decide whether they pass.
//!
//! The hub serves no signed key directory answers yet (see the posts
//! module README). To verify the published post as a viewer would, the
//! test plays the hub's directory role: it certifies a directory key with
//! the test's hub root key and signs the root key statement and key
//! standing answer from what `GET /identity/accounts/{account}/keys`
//! returned. The post and its publication record come from the hub.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Setup, hex, now};
use common::{Reply, get};
use serde_json::Value;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_ffi::{ErrorCode, RootKey, Session, ViewerState};
use ws_protocol::UnixTime;
use ws_protocol::directory::{
    HubKeyCertificate, HubKeyRole, HubKeyState, KeyStanding, RootKeyStatement,
};
use ws_protocol::identity::SignedDeviceCertificate;

fn unb64(value: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(value.as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}: {value}"))
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap_or_else(|e| panic!("{e}")))
        .collect()
}

fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|err| panic!("{err}"))
}

/// Sends a request with `body`, signed by `session` when one is given.
async fn call(
    setup: &Setup,
    session: Option<&Session>,
    method: &str,
    target: &str,
    body: &str,
) -> Reply {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let signature =
        session.map(|s| ok(s.sign_request(method, path, query, body.as_bytes(), now().as_secs())));
    setup
        .send(common::devices::request(
            method,
            target,
            body.to_owned(),
            signature.as_deref(),
        ))
        .await
}

#[track_caller]
fn assert_status(reply: &Reply, status: StatusCode) -> Value {
    assert_eq!(reply.status, status, "{:?}", reply.body);
    if reply.body.is_empty() {
        Value::Null
    } else {
        reply.json()
    }
}

#[sqlx::test(migrations = false)]
async fn create_an_account_add_a_device_publish_verify_and_sign_out(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let hub_root_key = setup.hub_root.verifying_key().as_bytes().to_vec();
    assert_eq!(
        ok(ws_ffi::hub_audience(&hub_root_key)),
        setup.audience.as_bytes().to_vec()
    );

    // 1. Reserve an account id for a new root key.
    let root = ok(RootKey::generate());
    let reply = call(
        &setup,
        None,
        "POST",
        "/identity/reservations",
        &root.reservation_body(),
    )
    .await;
    let reservation = assert_status(&reply, StatusCode::CREATED);
    let account = unhex(reservation["account"].as_str().unwrap_or_default());
    assert_eq!(account.len(), 16);

    // 2. Create the account: the root key certifies the first device key,
    //    and the device key signs the enrolment request.
    let first = ok(Session::generate(&account, &hub_root_key));
    let certificate = ok(root.certify_device(&account, &first.device_key(), now().as_secs()));
    let body = ok(first.create_account_body(&certificate, &root.verifying_key(), now().as_secs()));
    let reply = call(&setup, Some(&first), "POST", "/identity/accounts", &body).await;
    let created = assert_status(&reply, StatusCode::CREATED);
    assert_eq!(created["account"], first.account_text());
    assert_eq!(created["root_key_id"], hex(&root.key_id()));
    assert_eq!(created["device_key_id"], hex(&first.device_key_id()));

    // A restored session signs for the same account and hub.
    let first = ok(Session::restore(
        &ok(first.export_for_device_storage()),
        &hub_root_key,
    ));

    // 3. Add a second device to the account.
    let second = ok(Session::generate(&account, &hub_root_key));
    let certificate = ok(root.certify_device(&account, &second.device_key(), now().as_secs()));
    let body = ok(second.add_device_body(&certificate, &root.verifying_key(), now().as_secs()));
    let path = format!("/identity/accounts/{}/certificates", first.account_text());
    let reply = call(&setup, Some(&second), "POST", &path, &body).await;
    assert_status(&reply, StatusCode::CREATED);

    // 4. A signed read with a query, and a profile update.
    let keys_path = format!("/identity/accounts/{}/keys", first.account_text());
    let keys = assert_status(
        &call(&setup, Some(&second), "GET", &keys_path, "").await,
        StatusCode::OK,
    );
    assert_eq!(
        keys["root_key"],
        URL_SAFE_NO_PAD.encode(root.verifying_key())
    );
    assert_eq!(keys["devices"].as_array().map(Vec::len), Some(2));
    let reply = call(
        &setup,
        Some(&first),
        "PUT",
        "/profiles/me",
        r#"{"handle":"client.core","display_name":"Client Core"}"#,
    )
    .await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
    let following = assert_status(
        &call(&setup, Some(&first), "GET", "/social/following?limit=5", "").await,
        StatusCode::OK,
    );
    assert!(following.is_object());

    // 5. Publish a text post, and read it back unsigned.
    let signed = ok(first.sign_text_post(
        "Hello from the client core.",
        Some("en".into()),
        now().as_secs(),
    ));
    let reply = call(
        &setup,
        Some(&first),
        "PUT",
        &format!("/posts/{}", signed.post_id_text),
        &signed.body,
    )
    .await;
    let published = assert_status(&reply, StatusCode::CREATED);
    assert_eq!(published["post_id"], signed.post_id_text);
    let read = assert_status(
        &setup
            .send(get(&format!("/posts/{}", signed.post_id_text)))
            .await,
        StatusCode::OK,
    );
    let post = unb64(&read["post"]);
    let record = unb64(&read["publication"]);
    assert_eq!(post, signed.envelope);
    assert_eq!(ok(ws_ffi::post_id_text(&post)), signed.post_id_text);

    // 6. Verify the post as a viewer, with directory answers the test signs
    //    from the hub's records (see the module docs).
    let hub_now = UnixTime::from_secs(now().as_secs());
    let directory = ok(SigningKey::generate(SignatureAlgorithm::MlDsa65));
    let certify = |role, key: &VerifyingKey| {
        ok(ok(HubKeyCertificate::new(
            role,
            key,
            hub_now,
            hub_now.saturating_add(86_400),
            HubKeyState::Active,
        ))
        .sign(&setup.hub_root))
        .as_bytes()
        .to_vec()
    };
    let viewer = ok(ViewerState::new(&hub_root_key));
    viewer
        .add_hub_key_certificate(
            &certify(HubKeyRole::Directory, directory.verifying_key()),
            hub_now.as_secs(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    viewer
        .add_hub_key_certificate(
            &certify(HubKeyRole::Media, setup.media_key.verifying_key()),
            hub_now.as_secs(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let account_id =
        ws_protocol::AccountId::from_bytes(ok(account.clone().try_into().map_err(|_| "account")));
    let root_vk = ok(VerifyingKey::from_bytes(&unb64(&keys["root_key"])));
    let recorded_at = UnixTime::from_secs(keys["recorded_at"].as_u64().unwrap_or_default());
    let statement = ok(ok(RootKeyStatement::new(
        account_id,
        &root_vk,
        recorded_at,
        hub_now,
    ))
    .sign(&directory));
    ok(viewer.pin_root_key(&account, statement.as_bytes(), hub_now.as_secs()));
    let device = keys["devices"]
        .as_array()
        .and_then(|devices| {
            devices
                .iter()
                .find(|d| d["key_id"] == hex(&first.device_key_id()))
        })
        .unwrap_or_else(|| panic!("{keys}"));
    let standing = ok(ok(KeyStanding::new(
        account_id,
        hub_now,
        UnixTime::from_secs(device["recorded_at"].as_u64().unwrap_or_default()),
        ok(SignedDeviceCertificate::from_bytes(&unb64(
            &device["certificate"],
        ))),
        None,
    ))
    .sign(&directory));
    let shown = ok(viewer.verify_post(
        &record,
        &post,
        None,
        vec![standing.as_bytes().to_vec()],
        Some(signed.post_id.clone()),
        None,
        hub_now.as_secs(),
    ));
    assert_eq!(shown.post_id_text, signed.post_id_text);
    assert_eq!(shown.account, account);
    assert_eq!(shown.signer_key_id, first.device_key_id());
    assert_eq!(
        shown.blocks[0].text.as_deref(),
        Some("Hello from the client core.")
    );
    assert!(shown.received_at <= shown.published_at);
    // Without the standing answer the signer has none.
    assert_eq!(
        viewer
            .verify_post(&record, &post, None, vec![], None, None, hub_now.as_secs())
            .map(|_| ())
            .map_err(|e| e.code()),
        Err(ErrorCode::WrongSigner)
    );

    // 7. The root key revokes the second device. The route is unsigned.
    let revocation = ok(root.revoke_device(&account, &second.device_key_id(), now().as_secs()));
    let path = format!("/identity/accounts/{}/revocations", first.account_text());
    let receipt = assert_status(
        &call(&setup, None, "POST", &path, &revocation.body).await,
        StatusCode::CREATED,
    );
    assert_eq!(receipt["key_id"], hex(&second.device_key_id()));
    assert_eq!(receipt["kind"], "device_revocation");
    let refused = call(&setup, Some(&second), "GET", &keys_path, "").await;
    let problem = refused.assert_problem(StatusCode::UNAUTHORIZED);
    assert_eq!(problem["code"], "wrong_signer");

    // 8. The first device signs out. The route is unsigned, and the
    //    session signs nothing afterwards.
    let sign_out = ok(first.sign_out(now().as_secs()));
    let path = format!("/identity/accounts/{}/sign-outs", first.account_text());
    let receipt = assert_status(
        &call(&setup, None, "POST", &path, &sign_out.body).await,
        StatusCode::CREATED,
    );
    assert_eq!(receipt["kind"], "sign_out");
    assert_eq!(receipt["key_id"], hex(&first.device_key_id()));
    assert_eq!(
        first
            .sign_request("GET", &keys_path, "", b"", now().as_secs())
            .map_err(|e| e.code()),
        Err(ErrorCode::SignedOut)
    );
}

#[sqlx::test(migrations = false)]
async fn the_hub_refuses_a_request_signed_for_another_hub(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let hub_root_key = setup.hub_root.verifying_key().as_bytes().to_vec();
    let other_hub = ok(RootKey::generate()).verifying_key();

    let root = ok(RootKey::generate());
    let reply = call(
        &setup,
        None,
        "POST",
        "/identity/reservations",
        &root.reservation_body(),
    )
    .await;
    let account = unhex(
        assert_status(&reply, StatusCode::CREATED)["account"]
            .as_str()
            .unwrap_or_default(),
    );
    // The session names another hub's audience, so its signature fails
    // at the hub with bad_signature (identity section 10.2).
    let elsewhere = ok(Session::generate(&account, &other_hub));
    let certificate = ok(root.certify_device(&account, &elsewhere.device_key(), now().as_secs()));
    let body =
        ok(elsewhere.create_account_body(&certificate, &root.verifying_key(), now().as_secs()));
    let reply = call(
        &setup,
        Some(&elsewhere),
        "POST",
        "/identity/accounts",
        &body,
    )
    .await;
    assert_eq!(
        reply.assert_problem(StatusCode::UNAUTHORIZED)["code"],
        "bad_signature"
    );
    // The same steps for this hub pass.
    let here = ok(Session::generate(&account, &hub_root_key));
    let certificate = ok(root.certify_device(&account, &here.device_key(), now().as_secs()));
    let body = ok(here.create_account_body(&certificate, &root.verifying_key(), now().as_secs()));
    let reply = call(&setup, Some(&here), "POST", "/identity/accounts", &body).await;
    assert_status(&reply, StatusCode::CREATED);
}
