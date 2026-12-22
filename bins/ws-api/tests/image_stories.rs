//! Image stories with the real identity, directory and media modules on
//! hub clocks the tests set: a story with a fresh expiring 9:16 manifest
//! is published and served, verified by the client core's verifier, and
//! each refusal of section 10 at its exact edge.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, manual_registry};
use common::hub::{Viewer, certificates, list as list_b64, settings};
use common::images::png;
use common::storage::{self, PROVIDER, TempDir};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_identity::ManualClock;
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::identity::Audience;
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
    let registry = manual_registry(&clock);
    registry
        .migrate(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let audience = Audience::of(common::hub::root().verifying_key());
    let mut hs = settings(certificates(at));
    let gk = config.grant_key.verifying_key();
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
    let idir = ws_identity::IdentityDirectory::with_clock(clock.clone());
    let (mk, dir_state) = ws_api::load_hub_keys(pool, &idir, hs)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let esigner = dir_state.export_signer();
    let pp = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let hosted = ws_api::hosted::claim(&config, pp)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .first_step_pause(std::time::Duration::from_millis(10))
        .start_with_clock(&config, dir_state.keys(), sclock.clone())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM storage.metering")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rows, 1, "hosted storage's first metering step");
    let id_with_clock =
        |c: &Arc<ManualClock>| ws_identity::IdentityDirectory::with_clock(c.clone());
    let state = ws_api::with_hosted_media(
        ws_core::AppState::new(pool.clone())
            .with_request_verifier(ws_identity::IdentityVerifier::with_clock(
                audience,
                clock.clone(),
            ))
            .with_key_directory(id_with_clock(&clock))
            .with_key_records(id_with_clock(&clock))
            .with_account_standing(id_with_clock(&clock))
            .with_follow_graph(ws_social::SocialGraph::new())
            .with_account_exports(registry.account_exports())
            .with_hub_directory(dir_state)
            .with_export_signer(esigner)
            .with_manifest_records(ws_media::MediaRecords)
            .with_manifest_users(ws_stories::ChainedManifestUsers::new(
                ws_posts::PostsManifests,
                ws_stories::StoriesManifests::new(id_with_clock(&clock)),
            ))
            .with_published_posts(ws_posts::PostsRecords)
            .with_published_comments(ws_comments::CommentRecords)
            .with_media_delisting(ws_media::Delister(ws_posts::PostsManifests))
            .with_record_signer(mk.clone()),
        hosted.media.clone(),
    );
    let limits = ws_api::config::Limits {
        rate: ws_api::config::RateLimits::off(),
        ..Default::default()
    };
    let app = ws_api::mount_storage(
        ws_api::app(&registry, state.clone(), limits).unwrap_or_else(|e| panic!("{e}")),
        hosted.router.clone(),
    );
    (
        Setup {
            app,
            audience,
            hub_root: Arc::new(common::hub::root()),
            media_key: mk,
            state,
            clock: Some(clock.clone()),
        },
        clock,
        sclock,
        hosted,
        dir,
    )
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
    // check-allow(test-clock): the hub's certificates start from a time the test then sets by hand.
    let p = common::devices::now().as_secs() + 100_000;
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

    // After the story ends, the manifest deletion succeeds (finding 5).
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
    // check-allow(test-clock): the hub's certificates start from a time the test then sets by hand.
    let p = common::devices::now().as_secs() + 200_000;
    // Start the hub at p - 300 so we can register the manifest whose
    // created_at = p - 300 before the stored hub clock advances.
    let (s, clock, sclock, _hosted, _d) = start(&pool, p - 300).await;
    let q = s.device().await;
    let other = s.device().await;
    let ut = |t: u64| UnixTime::from_secs(t);
    let set = |t: u64| {
        clock.set(t);
        sclock.set(ut(t));
    };
    // Register manifests with old created_at while the hub clock is low.
    set(p - 300);
    let (old_id, old_pid) = mfst(&s, &q, &[&png(22090, 6)], ut(p - 300)).await;
    set(p - 299);
    let (fresh_id, fresh_pid) = mfst(&s, &q, &[&png(22090, 7)], ut(p - 299)).await;
    // expires_at = P: register at p - 1 so the media module's check passes.
    set(p - 1);
    let (exp_p_id, exp_p_pid) = mfst_opts(&s, &q, &[&png(22090, 8)], ut(p - 1), Some(ut(p))).await;
    let (exp_p1_id, exp_p1_pid) =
        mfst_opts(&s, &q, &[&png(22090, 9)], ut(p - 1), Some(ut(p + 1))).await;
    set(p);
    let (good_id, good_pid) = mfst(&s, &q, &[&photo9x16()], ut(p)).await;
    let lp = png(22090, 3);
    let lpid = ContentId::of(&lp);
    let (lid, _) = mfst_opts(&s, &q, &[&lp], ut(p), None).await;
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
            {
                let im = ImageBlock::new(lpid, AspectRatio::Portrait9x16, "")
                    .unwrap_or_else(|e| panic!("{e}"));
                StoryContent::Image {
                    manifest: lid,
                    image: im,
                }
            },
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
            "square original",
            {
                let im = ImageBlock::new(sqpid, AspectRatio::Portrait9x16, "")
                    .unwrap_or_else(|e| panic!("{e}"));
                StoryContent::Image {
                    manifest: sqid,
                    image: im,
                }
            },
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
    let bid = ContentId::of(&bad);
    let r = s
        .send(s.signed(
            &q,
            "PUT",
            &format!("/stories/{}", bid.to_text()),
            &json!({"story": URL_SAFE_NO_PAD.encode(&bad)}).to_string(),
        ))
        .await;
    assert_eq!(
        r.assert_problem(StatusCode::FORBIDDEN)["code"],
        "bad_signature"
    );

    // Finding 2 order: expired manifest before not_normalized. The exp_p
    // manifest has expires_at = P, so it is expired at the story's P.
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

    // Finding 3: retry after DELETE story + DELETE manifest -> story_deleted.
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

    // Finding 3: live story whose manifest expired at retry time -> 200.
    // The manifest expires at p + 100, the story at p + DAY.
    let (rid, rpid) = mfst_opts(&s, &q, &[&png(22090, 11)], ut(p), Some(ut(p + 100))).await;
    let re = sign(&q, p, icontent(rid, rpid));
    assert_eq!(put(&s, &q, &re).await.status, StatusCode::CREATED);
    set(p + 200);
    assert_eq!(
        put(&s, &q, &re).await.status,
        StatusCode::OK,
        "retry after manifest expired"
    );

    // Finding 1: a refusal stores the clock reading.
    set(p + 5);
    let lp2 = png(22090, 12);
    let lp2id = ContentId::of(&lp2);
    let (lid2, _) = mfst_opts(&s, &q, &[&lp2], UnixTime::from_secs(p + 5), None).await;
    let im =
        ImageBlock::new(lp2id, AspectRatio::Portrait9x16, "").unwrap_or_else(|e| panic!("{e}"));
    let _ = put(
        &s,
        &q,
        &sign(
            &q,
            p + 5,
            StoryContent::Image {
                manifest: lid2,
                image: im,
            },
        ),
    )
    .await;
    let row: (i64,) = sqlx::query_as("SELECT value FROM identity.clock")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        row.0 >= i64::try_from(p + 5).unwrap_or(0),
        "clock stored after lasting_manifest"
    );
    // aspect_mismatch
    let (sq2id, sq2pid) = mfst(&s, &q, &[&square()], UnixTime::from_secs(p + 5)).await;
    let im =
        ImageBlock::new(sq2pid, AspectRatio::Portrait9x16, "").unwrap_or_else(|e| panic!("{e}"));
    let _ = put(
        &s,
        &q,
        &sign(
            &q,
            p + 5,
            StoryContent::Image {
                manifest: sq2id,
                image: im,
            },
        ),
    )
    .await;
    let row: (i64,) = sqlx::query_as("SELECT value FROM identity.clock")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        row.0 >= i64::try_from(p + 5).unwrap_or(0),
        "clock stored after aspect_mismatch"
    );
}
