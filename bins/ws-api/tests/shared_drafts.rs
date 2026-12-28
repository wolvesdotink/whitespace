//! The photos of the drafts that the members of an organisation share, and the
//! publication of one, against the whole hub. Who reads and writes a draft is in
//! `crates/modules/organisations/tests/drafts.rs`.

use crate::common;
use crate::organisation_accounts::{
    as_org, granted, join, post_by, published, put, refused, replaced, revoke, storing, suspend,
    working_together,
};

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::organisations::{open_voices, path, tell, verify, with_account};
use common::reports::{id, removed};
use common::storage::{delete_unposted, manifest, register, upload};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::RateLimits;
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post};
use ws_protocol::terms::{Side, Terms, TermsSignature};
use ws_protocol::{ContentId, MediaType, UnixTime};

fn draft(org: &Device, key: u8) -> String {
    format!("{}/drafts/{}", path(org), hex(&[key; 16]))
}

/// The content of a draft with `text` and with `photos` of the upload list `list`.
fn content(text: &str, photos: &[&[u8]], list: Option<ContentId>) -> Value {
    let photo = |bytes: &&[u8]| json!({"original": ContentId::of(bytes).to_text(), "aspect_ratio": 1, "alt_text": "Moss."});
    let photos: Vec<Value> = photos.iter().map(photo).collect();
    json!({
        "text": text, "language": null, "paid_partnership": false, "photos": photos,
        "manifest": list.map(|list| list.to_text()),
    })
}

/// `by` saves `content` as the draft `key` of `org` in place of `replaces`.
async fn save(
    setup: &Setup,
    by: &Device,
    (org, key): (&Device, u8),
    replaces: Option<u32>,
    content: &Value,
) -> Reply {
    let mut body = json!({"content": content});
    if let Some(version) = replaces {
        body["replaces"] = json!(version);
    }
    tell(setup, by, "PUT", &draft(org, key), &body).await
}

/// `owner` uploads `photos` for `org` and registers one upload list of them, which
/// the shared key signed at `at`.
async fn uploaded(
    setup: &Setup,
    owner: &Device,
    org: &Device,
    photos: &[&[u8]],
    at: UnixTime,
) -> ContentId {
    for photo in photos {
        let grant = granted(setup, owner, Some(org), photo).await.json();
        upload(setup, grant["grant"].as_str().unwrap(), photo).await;
    }
    listed(setup, owner, org, photos, at).await
}

/// `owner` registers an upload list of `photos`, which the hub holds already for
/// `org`.
async fn listed(
    setup: &Setup,
    owner: &Device,
    org: &Device,
    photos: &[&[u8]],
    at: UnixTime,
) -> ContentId {
    let files: Vec<_> = photos
        .iter()
        .map(|photo| (*photo, MediaType::Png))
        .collect();
    let (list, body) = manifest(org, &files, at, None);
    let at = format!(
        "/media/manifests/{}?organisation={}",
        list.to_text(),
        id(org)
    );
    let registered = setup.send(setup.signed(owner, "PUT", &at, &body)).await;
    assert_eq!(
        registered.status,
        StatusCode::CREATED,
        "{:?}",
        registered.body
    );
    list
}

/// A post of `org` signed by `by` that shows `photo` of the upload list `list`.
fn with_photo(setup: &Setup, by: &Device, photo: &[u8], list: ContentId) -> (String, String) {
    let photo = ImageBlock::new(ContentId::of(photo), AspectRatio::Square, "Moss.");
    let blocks = vec![Block::Image(photo.unwrap())];
    let post = Post::new(by.account, setup.now(), Some(list), blocks).unwrap();
    published(&post, by)
}

/// `post` as the publication of version `version` of the draft `key`.
fn from_draft(post: &(String, String), key: u8, version: u32) -> (String, String) {
    let mut body: Value = serde_json::from_str(&post.1).unwrap();
    body["shared_draft"] = json!({"id": hex(&[key; 16]), "version": version});
    (post.0.clone(), body.to_string())
}

#[sqlx::test(migrations = false)]
async fn every_member_loads_the_photos_of_a_draft_until_it_lets_them_go(pool: PgPool) {
    let (site, _hosted, _dir) = storing(&pool, Arc::default()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (org, member) = (with_account(&site).await, setup.device().await);
    join(setup, owner, &member, &path(&org), "member").await;
    let photos = [1, 2].map(|seed| common::images::png(12_600, seed));
    let [one, two] = [&photos[0][..], &photos[1][..]];
    let first = uploaded(setup, owner, &org, &[one, two], setup.now()).await;

    let wrong = [
        content("", &[one], Some(first)),
        content("Moss", &[], Some(first)),
    ];
    for wrong in wrong {
        let kept_apart = save(setup, owner, (&org, 9), None, &wrong).await;
        refused(&kept_apart, 400, "invalid_draft");
    }
    let whole = content("", &[two, one], Some(first));
    let saved = save(setup, owner, (&org, 9), None, &whole).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{:?}", saved.body);
    let served = async |photo: &[u8]| {
        let at = format!(
            "/hosted-storage/v1/objects/{}",
            ContentId::of(photo).to_text()
        );
        setup.send(get(&at)).await.status
    };
    let read = site.own(&member, &draft(&org, 9)).await;
    assert_eq!(read["content"], whole);
    let files = read["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["original"], json!(ContentId::of(one).to_text()));
    assert_eq!(
        (&files[0]["size"], &files[0]["removed"]),
        (&json!(one.len()), &json!(false))
    );
    assert_eq!(files[0]["media_type"], json!("image/png"));
    assert!(files[0]["locations"][0]["base_url"].is_string());

    // The upload list stays for as long as the draft names it, and no longer.
    assert_eq!(delete_unposted(setup).await, 0);
    let second = listed(setup, owner, &org, &[one], setup.now()).await;
    let fewer = content("", &[one], Some(second));
    let saved = save(setup, owner, (&org, 9), Some(1), &fewer).await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    site.run_outbox().await;
    assert_eq!(
        [served(one).await, served(two).await],
        [StatusCode::OK, StatusCode::NOT_FOUND]
    );

    // The post has a list of its own over the same file, and keeps the photo when
    // the draft ends.
    let earlier = UnixTime::from_secs(setup.now().as_secs() - 60);
    let own = listed(setup, owner, &org, &[one], earlier).await;
    let post = with_photo(setup, &org, one, own);
    let post = put(setup, owner, &from_draft(&post, 9, 2)).await;
    assert_eq!(post.status, StatusCode::CREATED, "{:?}", post.body);
    site.run_outbox().await;
    assert_eq!(served(one).await, StatusCode::OK);
    let late = save(setup, owner, (&org, 8), None, &fewer).await;
    refused(&late, 409, "draft_photos_missing");

    // A draft that nobody saved for 184 days ends, and its photo with it.
    let third = uploaded(setup, owner, &org, &[two], setup.now()).await;
    let old = save(
        setup,
        owner,
        (&org, 7),
        None,
        &content("", &[two], Some(third)),
    )
    .await;
    assert_eq!(old.status, StatusCode::CREATED, "{:?}", old.body);
    assert_eq!(served(two).await, StatusCode::OK);
    let aged = "UPDATE organisations.drafts SET saved_at = saved_at - interval '185 days'";
    sqlx::query(aged).execute(&pool).await.unwrap();
    ws_organisations::forget_old_drafts(&setup.state)
        .await
        .unwrap();
    site.run_outbox().await;
    assert_eq!(served(two).await, StatusCode::NOT_FOUND);
}

/// A removal of a request to work together withholds the files of its drafts, and a
/// shared draft over the same upload list, saved before or after, keeps none of them.
#[sqlx::test(migrations = false)]
async fn a_draft_brings_no_photo_of_a_removed_request_back(pool: PgPool) {
    let (site, _hosted, _dir) = storing(&pool, Arc::default()).await;
    let (setup, owner, person) = (&site.setup, &site.owner, &site.reporter);
    let org = with_account(&site).await;
    let request = working_together(setup, person, &org, owner).await;
    let path = format!("/collaborations/requests/{request}");
    let last_day = setup.now().as_secs() / 86_400 + 1;
    let part = json!({"kind": "post", "by": "second", "shows": "Moss.", "last_day": last_day});
    let words = json!({"number": 1, "owner": "second", "answer_days": 7, "change_rounds": 2,
        "public_days": 90, "shares_figures": false, "title": "A walk", "agreed": "",
        "note": "", "parts": [part]});
    let terms = tell(setup, person, "POST", &format!("{path}/terms"), &words).await;
    let terms = terms.json()["versions"][0]["terms"].clone();
    let terms = URL_SAFE_NO_PAD.decode(terms.as_str().unwrap()).unwrap();
    let signatures = format!("{path}/signatures");
    let sides = [
        (person, Side::First, signatures.clone()),
        (owner, Side::Second, as_org(&signatures, &org)),
    ];
    for (by, side, at) in sides {
        let terms = Terms::from_bytes(&terms).unwrap();
        let signature = TermsSignature::new(by.account, side, setup.now(), terms);
        let signature = signature.sign(&by.key).unwrap();
        let signature = URL_SAFE_NO_PAD.encode(signature.as_bytes());
        let body = json!({"number": 1, "signature": signature});
        let signed = tell(setup, by, "POST", &at, &body).await;
        assert!(signed.status.is_success(), "{:?}", signed.body);
    }

    let photo = common::images::png(12_600, 1);
    let list = uploaded(setup, owner, &org, &[&photo], setup.now()).await;
    let (_, post) = with_photo(setup, &org, &photo, list);
    let post: Value = serde_json::from_str(&post).unwrap();
    let drafts = as_org(&format!("{path}/drafts"), &org);
    let body = json!({"number": 1, "part": 0, "post": post["post"]});
    let submitted = tell(setup, owner, "POST", &drafts, &body).await;
    assert!(submitted.status.is_success(), "{:?}", submitted.body);
    let shared = content("", &[&photo], Some(list));
    let before = save(setup, owner, (&org, 7), None, &shared).await;
    assert_eq!(before.status, StatusCode::CREATED, "{:?}", before.body);
    let served = async || {
        site.run_outbox().await;
        let renewed = ws_media::renew_leases(&setup.state).await;
        assert!(renewed.is_ok_and(|report| report.failed == 0));
        let photo = ContentId::of(&photo).to_text();
        let at = format!("/hosted-storage/v1/objects/{photo}");
        setup.send(get(&at)).await.status
    };
    assert_eq!(served().await, StatusCode::OK);

    let named = json!({"collaboration_request_id": request});
    let about = json!({"kind": "request", "author": id(&org),
                       "collaboration_request_id": request});
    let case = site.case_of(named, about).await;
    site.decide(&case, removed()).await;
    assert_eq!(served().await, StatusCode::NOT_FOUND);
    let after = save(setup, owner, (&org, 8), None, &shared).await;
    refused(&after, 409, "draft_photos_missing");
}

/// The words of a draft stay readable on a hub that turned its storage off.
#[sqlx::test(migrations = false)]
async fn a_draft_with_photos_reads_without_hosted_storage(pool: PgPool) {
    let (site, _hosted, _dir) = storing(&pool, Arc::default()).await;
    let org = with_account(&site).await;
    let photo = common::images::png(12_600, 1);
    let list = uploaded(&site.setup, &site.owner, &org, &[&photo], site.setup.now()).await;
    let whole = content("Moss", &[&photo], Some(list));
    let saved = save(&site.setup, &site.owner, (&org, 9), None, &whole).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{:?}", saved.body);

    let mut off = Setup::start(pool).await;
    open_voices(&mut off, RateLimits::off());
    let read = off.call(&site.owner, "GET", &draft(&org, 9)).await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    let read = read.json();
    assert_eq!((&read["content"], &read["files"]), (&whole, &json!([])));
}

/// A draft names only what is the organisation's own and what no decision withholds.
#[sqlx::test(migrations = false)]
async fn a_draft_brings_no_photo_of_somebody_else_or_of_a_removed_post(pool: PgPool) {
    let (site, _hosted, _dir) = storing(&pool, Arc::default()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let org = with_account(&site).await;
    let photo = common::images::png(12_600, 1);
    let grant = granted(setup, owner, None, &photo).await.json();
    upload(setup, grant["grant"].as_str().unwrap(), &photo).await;
    let own = register(setup, owner, &[&photo], setup.now(), None).await;
    let stolen = save(
        setup,
        owner,
        (&org, 9),
        None,
        &content("", &[&photo], Some(own)),
    )
    .await;
    refused(&stolen, 409, "draft_photos_missing");

    let photo = common::images::png(12_600, 2);
    let list = uploaded(setup, owner, &org, &[&photo], setup.now()).await;
    let with_it = content("", &[&photo], Some(list));
    let before = save(setup, owner, (&org, 7), None, &with_it).await;
    assert_eq!(before.status, StatusCode::CREATED, "{:?}", before.body);
    let post = with_photo(setup, &org, &photo, list);
    assert_eq!(put(setup, owner, &post).await.status, StatusCode::CREATED);
    let post = post.0.replace("/posts/", "");
    let shown = json!({"kind": "post", "author": id(&org), "post_id": post});
    let case = site.case_of(json!({"post_id": post}), shown).await;
    site.decide(&case, removed()).await;
    site.run_outbox().await;
    let after = save(setup, owner, (&org, 8), None, &with_it).await;
    refused(&after, 409, "draft_photos_missing");
    let at = format!(
        "/hosted-storage/v1/objects/{}",
        ContentId::of(&photo).to_text()
    );
    assert_eq!(setup.send(get(&at)).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn a_draft_is_published_once_and_in_the_version_that_was_read(pool: PgPool) {
    let site = crate::organisation_accounts::moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (org, editor) = (with_account(&site).await, setup.device().await);
    join(setup, owner, &editor, &path(&org), "editor").await;
    let saved = save(setup, owner, (&org, 9), None, &content("Moss", &[], None)).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{:?}", saved.body);
    let saved = save(
        setup,
        owner,
        (&org, 9),
        Some(1),
        &content("Moss.", &[], None),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);

    let old = from_draft(&post_by(setup, &org, &org, "Moss"), 9, 1);
    refused(
        &put(setup, &editor, &old).await,
        409,
        "shared_draft_changed",
    );
    let mine = from_draft(&post_by(setup, &editor, &editor, "Moss."), 9, 2);
    refused(&put(setup, &editor, &mine).await, 400, "malformed");
    // A post that the hub refuses for itself leaves the draft.
    let forged = from_draft(&post_by(setup, &org, &editor, "Moss."), 9, 2);
    refused(&put(setup, &editor, &forged).await, 403, "wrong_signer");
    let read = setup.call(&editor, "GET", &draft(&org, 9)).await;
    assert_eq!(read.json()["version"], json!(2));

    let posts = [&owner, &&editor].map(|by| {
        let text = format!("Moss, by {}.", id(by));
        from_draft(&post_by(setup, &org, &org, &text), 9, 2)
    });
    let (one, two) = tokio::join!(put(setup, owner, &posts[0]), put(setup, &editor, &posts[1]));
    let (first, second, by, post) = if one.status == StatusCode::CREATED {
        (one, two, owner, &posts[0])
    } else {
        (two, one, &editor, &posts[1])
    };
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    refused(&second, 409, "shared_draft_gone");
    let again = put(setup, by, post).await;
    assert_eq!((again.status, again.json()), (StatusCode::OK, first.json()));
    let read = setup.call(&editor, "GET", &draft(&org, 9)).await;
    refused(&read, 404, "draft_not_found");
}

/// Reading stays with every member. Writing needs neither a website nor a page that
/// stands, as the words of the page do not, and a person who may act.
#[sqlx::test(migrations = false)]
async fn a_draft_can_be_written_while_the_page_is_not_public(pool: PgPool) {
    let site = crate::organisation_accounts::moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (org, editor) = (with_account(&site).await, setup.device().await);
    join(setup, owner, &editor, &path(&org), "editor").await;
    let change = async |sql: &'static str| {
        let changed = sqlx::query(sql).bind(&org.account.as_bytes()[..]);
        assert_eq!(changed.execute(&pool).await.unwrap().rows_affected(), 1);
    };
    let text = content("Moss.", &[], None);
    let publish = async || {
        let post = from_draft(&post_by(setup, &org, &org, "Moss."), 9, 1);
        put(setup, &editor, &post).await
    };
    change("DELETE FROM organisations.verified_websites WHERE organisation = $1").await;
    let saved = save(setup, &editor, (&org, 9), None, &text).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{:?}", saved.body);
    refused(&publish().await, 409, "page_not_public");
    verify(setup, &org).await;
    change("UPDATE organisations.organisations SET removed_by = ARRAY[id] WHERE id = $1").await;
    let saved = save(setup, &editor, (&org, 8), None, &text).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{:?}", saved.body);
    refused(&publish().await, 409, "page_not_public");

    suspend(setup, &editor).await;
    let read = setup.call(&editor, "GET", &draft(&org, 9)).await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    let delete = format!("{}?version=1", draft(&org, 9));
    for reply in [
        save(setup, &editor, (&org, 9), Some(1), &text).await,
        setup.call(&editor, "DELETE", &delete).await,
    ] {
        refused(&reply, 403, "account_suspended");
    }
}

/// A draft can wait for 184 days, so its photos outlast the key that listed them.
#[sqlx::test(migrations = false)]
async fn a_post_shows_photos_that_were_listed_long_ago_under_a_revoked_key(pool: PgPool) {
    let (site, _hosted, _dir) = storing(&pool, Arc::default()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let org = with_account(&site).await;
    let photo = common::images::png(12_600, 0x5a);
    let long_ago = UnixTime::from_secs(setup.now().as_secs() - 180 * 86_400);
    let list = uploaded(setup, owner, &org, &[&photo], long_ago).await;
    let earlier = "UPDATE media.manifests SET received_at = received_at - 180 * 86400";
    let earlier = sqlx::query(earlier).execute(&pool).await.unwrap();
    assert_eq!(earlier.rows_affected(), 1);
    let next = replaced(setup, owner, &org).await;
    let revoked = revoke(setup, owner, &org).await;
    assert_eq!(revoked.status, StatusCode::OK, "{:?}", revoked.body);
    let late = with_photo(setup, &org, &photo, list);
    refused(&put(setup, owner, &late).await, 403, "wrong_signer");
    let post = put(setup, owner, &with_photo(setup, &next, &photo, list)).await;
    assert_eq!(post.status, StatusCode::CREATED, "{:?}", post.body);
}
