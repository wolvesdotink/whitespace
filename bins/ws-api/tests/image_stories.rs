//! Image stories with the real identity, directory and media modules on
//! hub clocks the tests set: a story with a fresh expiring 9:16 manifest
//! is published and served, and each media refusal (expired, lasting
//! manifest, wrong account, unknown source, aspect mismatch, unused media)
//! tested at its exact edge, with refusal order and clock storage.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::hub::{Viewer, certificates, list as list_b64, settings};
use common::images::png;
use common::storage::{self, PROVIDER, TempDir};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_identity::ManualClock;
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::post::{AspectRatio, ImageBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId, UnixTime};

const DAY: u64 = 86_400;

fn unb64(v: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(v.as_str().unwrap_or_default())
        .unwrap_or_else(|e| panic!("{e}"))
}

async fn start(
    pool: &PgPool,
    at: u64,
) -> (
    Setup,
    Arc<ManualClock>,
    ws_storage::ManualClock,
    ws_api::hosted::Hosted,
    TempDir,
) {
    let clock = Arc::new(ManualClock::new(at));
    let sclock = ws_storage::ManualClock::new(UnixTime::from_secs(at));
    let dir = TempDir::new();
    let config = ws_api::config::HostedConfig {
        dir: dir.0.clone(),
        provider_id: ProviderId::from_bytes(PROVIDER),
        base_url: "https://hub.example/hosted-storage".to_owned(),
        grant_key: ws_media::GrantKey::from_seed(&storage::GRANT_SEED),
        retired_grant_key: None,
        limits: ws_media::Limits::default(),
        sweep_interval: std::time::Duration::from_secs(600),
        meter_interval: std::time::Duration::from_secs(3600),
        meter_lock_timeout: ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
        meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
    };
    let gk = config.grant_key.verifying_key();
    let mut hs = settings(certificates(at));
    hs.certificates.push(ws_directory::CertificateFile {
        name: "grant.cert".to_owned(),
        bytes: common::hub::key_certificate(
            gk,
            HubKeyRole::Grant,
            at - 60,
            at + 30 * DAY,
            HubKeyState::Active,
        ),
    });
    hs.grant_key = Some(gk.clone());
    let (s, hosted) =
        Setup::start_manual_hosted(pool.clone(), clock.clone(), hs, &config, sclock.clone())
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    (s, clock, sclock, hosted, dir)
}

fn icontent(mid: ContentId, pid: ContentId) -> StoryContent {
    StoryContent::Image {
        manifest: mid,
        image: ImageBlock::new(pid, AspectRatio::Portrait9x16, "A lake at dawn.")
            .unwrap_or_else(|e| panic!("{e}")),
    }
}

fn sign(dev: &Device, at: u64, c: StoryContent) -> Vec<u8> {
    Story::new(dev.account, UnixTime::from_secs(at), c)
        .and_then(|s| s.sign(&dev.key))
        .unwrap_or_else(|e| panic!("{e}"))
        .as_bytes()
        .to_vec()
}

fn sid(e: &[u8]) -> String {
    ContentId::of(e).to_text()
}

async fn put(s: &Setup, d: &Device, e: &[u8]) -> Reply {
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(e) }).to_string();
    s.send(s.signed(d, "PUT", &format!("/stories/{}", sid(e)), &body))
        .await
}

async fn live(s: &Setup, d: &Device) -> Value {
    let r = s
        .send(get(&format!(
            "/stories/by-account/{}",
            hex(d.account.as_bytes())
        )))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.json()
}

/// Uploads `photos`, registers a manifest at `at` with the given
/// `expiry`, or without expiry when `expiry` is `None`.
async fn mfst_opts(
    s: &Setup,
    d: &Device,
    photos: &[&[u8]],
    at: UnixTime,
    expiry: Option<UnixTime>,
) -> (ContentId, ContentId) {
    use axum::body::Body;
    use axum::http::{Request, header};
    use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
    for photo in photos {
        let (g, _) = storage::grant(s, d, photo).await;
        let env = URL_SAFE_NO_PAD.decode(&g).unwrap_or_else(|e| panic!("{e}"));
        let up = Request::post(format!("{}/v1/uploads", ws_api::config::STORAGE_PATH))
            .header(
                GRANT_HEADER,
                encode_grant_header(&env).unwrap_or_else(|e| panic!("{e}")),
            )
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, photo.len())
            .body(Body::from(photo.to_vec()))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(s.send(up).await.status, StatusCode::NO_CONTENT);
    }
    let entries: Vec<ObjectEntry> = photos
        .iter()
        .map(|p| {
            ObjectEntry::new(
                ContentId::of(p),
                u64::try_from(p.len()).unwrap_or(0),
                MediaType::Png,
                ObjectRole::Original,
                vec![ProviderId::from_bytes(PROVIDER)],
            )
            .unwrap_or_else(|e| panic!("{e}"))
        })
        .collect();
    let pid = ContentId::of(photos[0]);
    let built = Manifest::new(d.account, at, entries).unwrap_or_else(|e| panic!("{e}"));
    let built = match expiry {
        Some(exp) => built.with_expiry(exp).unwrap_or_else(|e| panic!("{e}")),
        None => built,
    };
    let m = built.sign(&d.key).unwrap_or_else(|e| panic!("{e}"));
    let mid = ContentId::of(m.as_bytes());
    let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(m.as_bytes()) }).to_string();
    let r = s
        .send(s.signed(
            d,
            "PUT",
            &format!("/media/manifests/{}", mid.to_text()),
            &body,
        ))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    (mid, pid)
}

async fn mfst(s: &Setup, d: &Device, photos: &[&[u8]], at: UnixTime) -> (ContentId, ContentId) {
    mfst_opts(
        s,
        d,
        photos,
        at,
        Some(UnixTime::from_secs(at.as_secs() + DAY)),
    )
    .await
}

fn photo9x16() -> Vec<u8> {
    png(22090, 1)
}
fn square() -> Vec<u8> {
    png(12440, 2)
}

#[sqlx::test(migrations = false)]
async fn an_image_story_is_published_and_served_with_its_manifest(pool: PgPool) {
    let p = 1_700_100_000;
    let (s, clock, sclock, _hosted, _d) = start(&pool, p).await;
    let quill = s.device().await;
    let brush = s.second_device(&quill).await;
    let reader = s.device().await;
    let (mid, pid) = mfst(&s, &brush, &[&photo9x16()], UnixTime::from_secs(p)).await;
    let env = sign(&quill, p, icontent(mid, pid));
    assert_eq!(put(&s, &quill, &env).await.status, StatusCode::CREATED);

    let page = live(&s, &quill).await;
    let stories = page["stories"]
        .as_array()
        .unwrap_or_else(|| panic!("array"));
    assert_eq!(stories.len(), 1);
    let st = &stories[0];
    assert!(st["manifest"].is_string(), "manifest is served");
    assert_eq!(st["display_hints"].as_array().map(|a| a.len()), Some(1));
    assert_eq!(st["display_hints"][0]["original"], pid.to_text());
    let standings = page["directory"]["key_standings"]
        .as_array()
        .unwrap_or_else(|| panic!("arr"));
    assert!(standings.len() >= 2, "both signers' standings");

    // The client core's verifier passes.
    let mut v = Viewer::of_test_root();
    v.learn(&s.send(get("/directory/hub-keys")).await.json(), s.now())
        .unwrap_or_else(|e| panic!("{e}"));
    let rp = format!(
        "/directory/accounts/{}/root-key",
        hex(quill.account.as_bytes())
    );
    v.pin(&quill.account, &s.send(get(&rp)).await.json(), s.now())
        .unwrap_or_else(|e| panic!("{e}"));
    for c in list_b64(&page["directory"]["hub_key_certificates"]) {
        v.state
            .keyring_mut()
            .add(&c, s.now())
            .unwrap_or_else(|e| panic!("{e}"));
    }
    v.state
        .verify_published_story(
            &unb64(&st["publication"]),
            &unb64(&st["story"]),
            Some(&unb64(&st["manifest"])),
            list_b64(&page["directory"]["key_standings"])
                .iter()
                .map(Vec::as_slice),
            None,
            Some(&quill.account),
            s.now(),
        )
        .unwrap_or_else(|e| panic!("verify failed: {e}"));

    // Manifest deletion while the story is live is refused.
    let mp = format!("/media/manifests/{}", mid.to_text());
    assert_eq!(
        s.send(s.signed(&quill, "DELETE", &mp, ""))
            .await
            .assert_problem(StatusCode::CONFLICT)["code"],
        "manifest_in_use"
    );

    // A retry answers 200.
    assert_eq!(put(&s, &quill, &env).await.status, StatusCode::OK);

    // The image story appears in GET /stories/following.
    s.send(s.signed(
        &reader,
        "PUT",
        &format!("/social/following/{}", hex(quill.account.as_bytes())),
        "",
    ))
    .await;
    let fw = s.call(&reader, "GET", "/stories/following").await;
    assert_eq!(fw.status, StatusCode::OK);
    assert_eq!(fw.json()["accounts"][0]["newest_story_id"], sid(&env));

    // After the story ends, the manifest deletion succeeds.
    clock.set(p + DAY);
    sclock.set(UnixTime::from_secs(p + DAY));
    assert!(
        live(&s, &quill).await["stories"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        s.send(s.signed(&quill, "DELETE", &mp, "")).await.status,
        StatusCode::NO_CONTENT
    );
}

#[sqlx::test(migrations = false)]
async fn an_image_story_is_refused_for_each_media_check(pool: PgPool) {
    let p = 1_700_200_000;
    let (s, clock, sclock, _hosted, _d) = start(&pool, p - 300).await;
    let q = s.device().await;
    let other = s.device().await;
    let ut = |t: u64| UnixTime::from_secs(t);
    let set = |t: u64| {
        clock.set(t);
        sclock.set(ut(t));
    };
    set(p - 300);
    let (old_id, old_pid) = mfst(&s, &q, &[&png(22090, 6)], ut(p - 300)).await;
    set(p - 299);
    let (fresh_id, fresh_pid) = mfst(&s, &q, &[&png(22090, 7)], ut(p - 299)).await;
    set(p - 1);
    let (exp_p_id, exp_p_pid) = mfst_opts(&s, &q, &[&png(22090, 8)], ut(p - 1), Some(ut(p))).await;
    let (exp_p1_id, exp_p1_pid) =
        mfst_opts(&s, &q, &[&png(22090, 9)], ut(p - 1), Some(ut(p + 1))).await;
    set(p);
    let (good_id, good_pid) = mfst(&s, &q, &[&photo9x16()], ut(p)).await;
    let (lid, lpid) = mfst_opts(&s, &q, &[&png(22090, 3)], ut(p), None).await;
    let (oid, opid) = mfst(&s, &other, &[&photo9x16()], ut(p)).await;
    let (sqid, sqpid) = mfst(&s, &q, &[&square()], ut(p)).await;
    let (twoid, twopid) = mfst(&s, &q, &[&png(22090, 4), &png(22090, 5)], ut(p)).await;

    let cases: &[(&str, StoryContent, StatusCode, &str)] = &[
        (
            "created_at = P - 300",
            icontent(old_id, old_pid),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expired",
        ),
        (
            "expires_at = P",
            icontent(exp_p_id, exp_p_pid),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expired",
        ),
        (
            "lasting manifest",
            icontent(lid, lpid),
            StatusCode::UNPROCESSABLE_ENTITY,
            "lasting_manifest",
        ),
        (
            "wrong account",
            icontent(oid, opid),
            StatusCode::FORBIDDEN,
            "wrong_account",
        ),
        (
            "unknown source",
            icontent(sqid, good_pid),
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_source",
        ),
        (
            "square original",
            icontent(sqid, sqpid),
            StatusCode::UNPROCESSABLE_ENTITY,
            "aspect_mismatch",
        ),
        (
            "two originals",
            icontent(twoid, twopid),
            StatusCode::UNPROCESSABLE_ENTITY,
            "unused_media",
        ),
    ];
    for (label, content, status, code) in cases {
        let e = sign(&q, p, content.clone());
        assert_eq!(
            put(&s, &q, &e).await.assert_problem(*status)["code"],
            *code,
            "{label}"
        );
    }
    // Exact bounds that pass.
    assert_eq!(
        put(&s, &q, &sign(&q, p, icontent(fresh_id, fresh_pid)))
            .await
            .status,
        StatusCode::CREATED,
        "P - 299"
    );
    assert_eq!(
        put(&s, &q, &sign(&q, p, icontent(exp_p1_id, exp_p1_pid)))
            .await
            .status,
        StatusCode::CREATED,
        "exp P+1"
    );

    // Bad signature beside a missing manifest -> bad_signature.
    let mut bad = sign(&q, p, icontent(ContentId::of(b"a"), ContentId::of(b"b")));
    if let Some(b) = bad.last_mut() {
        *b ^= 0xff;
    }
    assert_eq!(
        put(&s, &q, &bad)
            .await
            .assert_problem(StatusCode::FORBIDDEN)["code"],
        "bad_signature"
    );

    // Expired manifest before not_normalized.
    let im = ImageBlock::new(exp_p_pid, AspectRatio::Portrait9x16, "caf\u{0065}\u{0301}")
        .unwrap_or_else(|e| panic!("{e}"));
    let e = sign(
        &q,
        p,
        StoryContent::Image {
            manifest: exp_p_id,
            image: im,
        },
    );
    assert_eq!(
        put(&s, &q, &e)
            .await
            .assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );

    // Retry after DELETE story + DELETE manifest -> story_deleted.
    let good = sign(&q, p, icontent(good_id, good_pid));
    assert_eq!(put(&s, &q, &good).await.status, StatusCode::CREATED);
    let sp = format!("/stories/{}", sid(&good));
    assert_eq!(
        s.send(s.signed(&q, "DELETE", &sp, "")).await.status,
        StatusCode::NO_CONTENT
    );
    let gmp = format!("/media/manifests/{}", good_id.to_text());
    assert_eq!(
        s.send(s.signed(&q, "DELETE", &gmp, "")).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        put(&s, &q, &good)
            .await
            .assert_problem(StatusCode::CONFLICT)["code"],
        "story_deleted"
    );

    // Live story whose manifest expired at retry time -> 200.
    let (rid, rpid) = mfst_opts(&s, &q, &[&png(22090, 11)], ut(p), Some(ut(p + 100))).await;
    let re = sign(&q, p, icontent(rid, rpid));
    assert_eq!(put(&s, &q, &re).await.status, StatusCode::CREATED);
    set(p + 200);
    assert_eq!(
        put(&s, &q, &re).await.status,
        StatusCode::OK,
        "retry after manifest expired"
    );

    // A refusal stores the hub clock reading. Reuse manifests from above;
    // set the clock strictly above every reading stored so far.
    set(p + 201);
    let e = sign(&q, p + 201, icontent(sqid, sqpid));
    assert_eq!(
        put(&s, &q, &e)
            .await
            .assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "aspect_mismatch"
    );
    let row: (i64,) = sqlx::query_as("SELECT value FROM identity.clock")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        row.0,
        i64::try_from(p + 201).unwrap(),
        "clock stored after aspect_mismatch"
    );
    set(p + 202);
    let e = sign(&q, p + 202, icontent(twoid, twopid));
    assert_eq!(
        put(&s, &q, &e)
            .await
            .assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "unused_media"
    );
    let row: (i64,) = sqlx::query_as("SELECT value FROM identity.clock")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        row.0,
        i64::try_from(p + 202).unwrap(),
        "clock stored after unused_media"
    );
}
