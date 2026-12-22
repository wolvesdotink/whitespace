//! The client core, `ws-ffi`, against the real hub: the production
//! registry, the identity module's verifier, its routes and the posts
//! module. Every body and signature here comes from `ws-ffi` and nothing
//! else, and the hub's own checks decide whether they pass.
//!
//! The viewer holds only the hub root key. It verifies the published post
//! from the bytes the hub serves: the hub key certificates, the root key
//! statement of the account, and the post with its publication record and
//! key standings.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Setup, hex, now};
use common::{Reply, get};
use serde_json::Value;
use sqlx::PgPool;
use ws_ffi::{ErrorCode, RootKey, Session, ViewerState};
use ws_protocol::UnixTime;

fn unb64(value: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(value.as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}: {value}"))
}

/// The base64url strings of a JSON list, decoded.
fn list(value: &Value) -> Vec<Vec<u8>> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(unb64)
        .collect()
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
    let signed = ok(first.sign_post(
        &ws_ffi::PostDraft::text("Hello from the client core.", Some("en".into())),
        None,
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

    // 6. Verify the post as a viewer that holds only the hub root key,
    //    from the bytes the hub serves: the hub key certificates, the root
    //    key statement of the account, and the key standings that come
    //    with the post.
    let hub_now = UnixTime::from_secs(now().as_secs());
    let viewer = ok(ViewerState::new(&hub_root_key));
    let hub_keys = assert_status(
        &setup.send(get("/directory/hub-keys")).await,
        StatusCode::OK,
    );
    for certificate in list(&hub_keys["certificates"]) {
        ok(viewer.add_hub_key_certificate(&certificate, hub_now.as_secs()));
    }
    let statement = assert_status(
        &setup
            .send(get(&format!(
                "/directory/accounts/{}/root-key",
                first.account_text()
            )))
            .await,
        StatusCode::OK,
    );
    ok(viewer.pin_root_key(
        &account,
        &unb64(&statement["statement"]),
        vec![],
        hub_now.as_secs(),
    ));
    for certificate in list(&read["directory"]["hub_key_certificates"]) {
        ok(viewer.add_hub_key_certificate(&certificate, hub_now.as_secs()));
    }
    let standings = list(&read["directory"]["key_standings"]);
    assert!(!standings.is_empty(), "{read}");
    let shown = ok(viewer.verify_post(
        &record,
        &post,
        None,
        standings,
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
    //    handle cannot sign afterwards.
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

/// The client core refuses before an upload exactly the media types the
/// hub's scan would refuse after it.
#[test]
fn the_client_core_knows_which_media_types_the_hub_scans() {
    for code in (1..=64).chain([999, u16::MAX]) {
        let media_type = ws_protocol::MediaType::from_code(code).unwrap();
        assert_eq!(
            ws_ffi::hub_accepts_media_type(code),
            ws_media::scans(media_type),
            "{code}"
        );
    }
}

/// The client core refuses before an upload exactly the sizes the hub's
/// scan would refuse after it as too large.
#[test]
fn the_client_core_knows_how_large_an_image_the_hub_scans() {
    let limits = ws_imaging::Limits::DEFAULT;
    assert_eq!(
        Some(ws_ffi::HUB_IMAGE_MAX_BYTES),
        u64::try_from(limits.max_input_bytes).ok()
    );
    assert_eq!(ws_ffi::HUB_IMAGE_MAX_PIXELS, limits.max_pixels);
    // The side limit never binds first: the longest side within the pixel
    // limit, at 16:9 (posts section 7.3), is within it.
    let longest = (limits.max_pixels * 16 / 9).isqrt();
    assert!(longest <= u64::from(limits.max_width.min(limits.max_height)));
}
