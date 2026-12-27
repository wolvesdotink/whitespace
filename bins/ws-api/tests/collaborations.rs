//! Two people who agree on terms, over the hub with every module: the
//! signatures verify against the device keys the identity module holds, and
//! the second one makes a project in the projects module. And what each of the
//! two learns of the other in their notifications. And the figures that a
//! sender attaches, from the social and the posts module, and the directory
//! with the accounts, profiles and followers of the hub.

use crate::common;

use std::num::NonZeroU32;
use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::images::png;
use common::notifications::{self, a_minute_later};
use common::recordings::video;
use common::relay::{self, PhotoNode, move_photos, relay_from};
use common::storage::{
    grant, grant_of, photo_post, register, register_files, start_hosted, upload,
    upload_and_register,
};
use common::stories::{self, DAY};
use common::{Reply, hub, run_outbox};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::RequestRecords;
use ws_core::CollaborationRequests;
use ws_core::{AccountSuspension, ProfileField, ProfileWords, PublishedProfiles};
use ws_identity::IdentityDirectory;
use ws_identity::ManualClock;
use ws_profiles::ProfileRecords;
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post, TextBlock, VideoBlock};
use ws_protocol::story::{Story, StoryContent, StoryWords, WordsPlace};
use ws_protocol::terms::{Side, Terms, TermsSignature};
use ws_protocol::{ContentId, MediaType, UnixTime};
use ws_stories::VideoStories;

/// The answer to a request with `body` that `device` signs.
async fn told(setup: &Setup, device: &Device, path: &str, body: &Value) -> Value {
    let request = setup.signed(device, "POST", path, &body.to_string());
    let reply = setup.send(request).await;
    assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
    reply.json()
}

/// `device` signs the newest version in `answer` for `side`. Returns the terms
/// as they stand then.
async fn sign(setup: &Setup, device: &Device, side: Side, path: &str, answer: &Value) -> Value {
    let version = &answer["versions"][0];
    let bytes = version["terms"].as_str().unwrap();
    let terms = Terms::from_bytes(&URL_SAFE_NO_PAD.decode(bytes).unwrap()).unwrap();
    let signature = TermsSignature::new(device.account, side, setup.now(), terms);
    let envelope = URL_SAFE_NO_PAD.encode(signature.sign(&device.key).unwrap().as_bytes());
    let body = json!({ "number": version["number"], "signature": envelope });
    told(setup, device, &format!("{path}/signatures"), &body).await
}

/// A request of `first` that `second` accepted, with terms that both signed and
/// that have a part of `second` for each of `kinds`. Returns the path of the
/// request.
async fn agreed(setup: &Setup, first: &Device, second: &Device, kinds: &[&str]) -> String {
    let setting = "/collaborations/requests-from";
    let everyone = json!({"requests_from": "everyone"}).to_string();
    let set = setup.send(setup.signed(second, "PUT", setting, &everyone));
    assert_eq!(set.await.status, StatusCode::NO_CONTENT);
    let request = json!({
        "account": hex(second.account.as_bytes()),
        "title": "A walk",
        "brief": "Ten photos of the harbour.",
        "creation_key": "0a".repeat(16),
    });
    let request = told(setup, first, "/collaborations/requests", &request).await;
    let path = format!(
        "/collaborations/requests/{}",
        request["id"].as_str().unwrap()
    );
    let accept = setup.signed(second, "POST", &format!("{path}/accept"), "");
    assert_eq!(setup.send(accept).await.status, StatusCode::NO_CONTENT);
    let last_day = setup.now().as_secs() / 86_400 + 1;
    let part = |kind: &&str| json!({ "kind": kind, "by": "second", "shows": "The harbour.", "last_day": last_day });
    let parts: Vec<_> = kinds.iter().map(part).collect();
    let words = json!({
        "number": 1, "owner": "second", "answer_days": 7, "change_rounds": 2,
        "public_days": 90, "shares_figures": false, "title": "Harbour", "agreed": "",
        "parts": parts, "note": "",
    });
    let written = told(setup, first, &format!("{path}/terms"), &words).await;
    let signed = sign(setup, first, Side::First, &path, &written).await;
    sign(setup, second, Side::Second, &path, &signed).await;
    path
}

/// Everyone may ask `device` from now on.
async fn takes_requests(setup: &Setup, device: &Device) {
    let everyone = json!({"requests_from": "everyone"}).to_string();
    let set = setup.signed(device, "PUT", "/collaborations/requests-from", &everyone);
    assert_eq!(setup.send(set).await.status, StatusCode::NO_CONTENT);
}

/// `device` publishes the signed post `post`.
async fn publish(setup: &Setup, device: &Device, post: &[u8]) -> Reply {
    let path = format!("/posts/{}", ContentId::of(post).to_text());
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(post) }).to_string();
    setup.send(setup.signed(device, "PUT", &path, &body)).await
}

/// The kinds of the notifications of `device` about the request `id`, newest
/// first.
async fn kinds(setup: &Setup, device: &Device, id: &str) -> Vec<String> {
    let told = notifications::told(setup, device, 0).await.into_iter();
    told.filter(|(_, about)| about["request"] == id)
        .map(|(_, about)| about["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn two_signatures_make_a_project_of_both(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (first, second) = (setup.device().await, setup.device().await);
    takes_requests(&setup, &second).await;
    let request = json!({
        "account": hex(second.account.as_bytes()),
        "title": "A walk",
        "brief": "Ten photos of the harbour.",
        "creation_key": "0a".repeat(16),
    });
    let request = told(&setup, &first, "/collaborations/requests", &request).await;
    let id = request["id"].as_str().unwrap();
    assert_eq!(
        kinds(&setup, &second, id).await,
        ["collaboration_requested"]
    );
    let block = format!("/social/blocks/{}", hex(first.account.as_bytes()));
    for (method, shown) in [("PUT", 0), ("DELETE", 1)] {
        assert!(
            setup
                .call(&second, method, &block)
                .await
                .status
                .is_success()
        );
        assert_eq!(kinds(&setup, &second, id).await.len(), shown);
    }
    let path = format!("/collaborations/requests/{id}");
    let accept = setup.signed(&second, "POST", &format!("{path}/accept"), "");
    assert_eq!(setup.send(accept).await.status, StatusCode::NO_CONTENT);
    assert_eq!(kinds(&setup, &second, id).await, [""; 0]);
    assert_eq!(kinds(&setup, &first, id).await, ["collaboration_accepted"]);

    let mut words = json!({
        "number": 1, "owner": "second", "answer_days": 7, "change_rounds": 2,
        "public_days": 90, "shares_figures": false, "title": "Harbour", "agreed": "",
        "parts": [{ "kind": "post", "by": "second", "shows": "The harbour.",
            "last_day": setup.now().as_secs() / 86_400 + 1 }],
        "note": "",
    });
    let mut answer = told(&setup, &first, &format!("{path}/terms"), &words).await;
    // Events have no order, so this one is handled before the next one is made.
    assert_eq!(kinds(&setup, &second, id).await, ["terms_written"]);
    for (device, side) in [(&first, Side::First), (&second, Side::Second)] {
        assert_eq!(answer["project"], Value::Null);
        answer = sign(&setup, device, side, &path, &answer).await;
    }
    assert_eq!(answer["holds"], 1);
    let project = format!("/projects/{}", answer["project"].as_str().unwrap());
    for (device, role) in [(&first, "admin"), (&second, "owner")] {
        let page = setup.call(device, "GET", &project).await.json();
        assert_eq!(
            (&page["name"], &page["role"]),
            (&json!("Harbour"), &json!(role))
        );
        assert_eq!(page["is_private"], true);
    }

    let signed = ["terms_signed", "collaboration_accepted"];
    assert_eq!(kinds(&setup, &first, id).await, signed);
    let signed = ["terms_signed", "terms_written"];
    assert_eq!(kinds(&setup, &second, id).await, signed);
    // A later version moves the notification of the first one up.
    a_minute_later(&setup).await;
    words["number"] = json!(2);
    told(&setup, &first, &format!("{path}/terms"), &words).await;
    let written = ["terms_written", "terms_signed"];
    assert_eq!(kinds(&setup, &second, id).await, written);
}

#[sqlx::test(migrations = false)]
async fn a_draft_is_checked_as_a_publication_and_keeps_its_photo(pool: PgPool) {
    let (mut setup, hosted, _dir) = start_hosted(&pool, None).await;
    let node = Arc::new(PhotoNode::default());
    relay_from(&mut setup, &hosted, node.clone());
    let (first, second) = (setup.device().await, setup.device().await);
    let path = agreed(&setup, &first, &second, &["post"; 2]).await;
    let photo = png(83 + 64 * 193 + 5, 1);
    let (grant, _) = grant(&setup, &second, &photo).await;
    let manifest = upload_and_register(&setup, &second, &grant, &photo).await;
    let signed = |ratio| {
        let block = ImageBlock::new(ContentId::of(&photo), ratio, "The harbour.").unwrap();
        let manifest = ContentId::from_text(&manifest).ok();
        let post = Post::new(
            second.account,
            setup.now(),
            manifest,
            vec![Block::Image(block)],
        );
        post.unwrap().sign(&second.key).unwrap().as_bytes().to_vec()
    };
    let submit = async |part: u32, post: &[u8]| {
        let body = json!({ "number": 1, "part": part, "post": URL_SAFE_NO_PAD.encode(post) });
        let path = format!("{path}/drafts");
        setup
            .send(setup.signed(&second, "POST", &path, &body.to_string()))
            .await
    };
    let refused = submit(0, &signed(AspectRatio::Landscape4x3)).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.json()["code"], "aspect_mismatch");
    assert_eq!(refused.json()["block"], 0);

    let draft = signed(AspectRatio::Square);
    for status in [StatusCode::CREATED, StatusCode::OK] {
        assert_eq!(submit(0, &draft).await.status, status);
    }
    let id = ContentId::of(&draft).to_text();
    let read = setup
        .call(&first, "GET", &format!("{path}/parts"))
        .await
        .json();
    assert_eq!(read["parts"][0]["drafts"][0]["id"], id);
    let request = path.trim_start_matches("/collaborations/requests/");
    let told = kinds(&setup, &first, request).await;
    assert!(told.contains(&"draft_submitted".to_owned()), "{told:?}");
    let one = format!("{path}/drafts/{id}");
    let read = setup.call(&first, "GET", &one).await.json();
    let bytes = |field: &Value| URL_SAFE_NO_PAD.decode(field.as_str().unwrap()).unwrap();
    assert_eq!(bytes(&read["post"]), draft);
    assert_eq!(ContentId::of(&bytes(&read["manifest"])).to_text(), manifest);
    assert_eq!(read["delisted"], json!([]));
    let standings = read["directory"]["key_standings"].as_array().unwrap();
    assert_eq!(standings.len(), 1, "one device signed both");
    // A photo on a node comes through the hub to the two sides alone.
    node.hold(&photo);
    move_photos(&pool).await;
    let stranger = setup.device().await;
    let relayed = relay::path(&id, &photo).replace("/relay/", "/relay-for-members/");
    for (reader, status) in [
        (&first, StatusCode::OK),
        (&second, StatusCode::OK),
        (&stranger, StatusCode::NOT_FOUND),
    ] {
        let reply = setup.call(reader, "GET", &relayed).await;
        assert_eq!(reply.status, status);
        assert_eq!(reply.body == photo, status == StatusCode::OK);
    }
    // Nobody published it, and its manifest is in use.
    let public = setup.call(&first, "GET", &format!("/posts/{id}")).await;
    assert_eq!(public.status, StatusCode::NOT_FOUND);
    let delete = format!("/media/manifests/{manifest}");
    let kept = setup.call(&second, "DELETE", &delete).await;
    assert_eq!(kept.json()["code"], "manifest_in_use");
    // Published, it keeps the manifest that it brought along.
    let approve = setup.call(&first, "POST", &format!("{one}/approval")).await;
    assert_eq!(approve.status, StatusCode::OK, "{:?}", approve.body);
    let publish = publish(&setup, &second, &draft).await;
    assert_eq!(publish.status, StatusCode::CREATED, "{:?}", publish.body);
    run_outbox(&pool).await;
    let kept = setup.call(&second, "DELETE", &delete).await;
    assert_eq!(kept.json()["code"], "manifest_in_use");

    let public = photo_post(&setup, &second, &photo).await;
    let post = setup
        .call(&second, "GET", &format!("/posts/{public}"))
        .await
        .json();
    let post = URL_SAFE_NO_PAD
        .decode(post["post"].as_str().unwrap())
        .unwrap();
    assert_eq!(submit(1, &post).await.json()["code"], "draft_used");
}

/// A post of `device` with the text `text`.
async fn posted(setup: &Setup, device: &Device, text: &str) -> String {
    let text = Block::Text(TextBlock::new(text).unwrap());
    let post = Post::new(device.account, setup.now(), None, vec![text]).unwrap();
    let envelope = post.sign(&device.key).unwrap();
    let id = ContentId::of(envelope.as_bytes()).to_text();
    let body = json!({"post": URL_SAFE_NO_PAD.encode(envelope.as_bytes())}).to_string();
    let put = setup.signed(device, "PUT", &format!("/posts/{id}"), &body);
    assert_eq!(setup.send(put).await.status, StatusCode::CREATED);
    id
}

#[sqlx::test(migrations = false)]
async fn a_request_carries_the_figures_its_sender_chose_as_they_were(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (sender, asked, reader, late) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    takes_requests(&setup, &asked).await;
    takes_requests(&setup, &reader).await;
    let (post, quiet) = (
        posted(&setup, &sender, "Moss.").await,
        posted(&setup, &sender, "Fern.").await,
    );
    let foreign = posted(&setup, &reader, "Moss.").await;
    let gone = posted(&setup, &sender, "Bark.").await;
    let deleted = setup
        .call(&sender, "DELETE", &format!("/posts/{gone}"))
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let follow = format!("/social/following/{}", hex(sender.account.as_bytes()));
    let like = format!("/social/post-likes/{post}");
    // 2 followers, 1 like and 3 views, and what comes later.
    let act = async |by: &Device, method: &str, path: &str, body: &Value| {
        let reply = setup.send(setup.signed(by, method, path, &body.to_string()));
        let reply = reply.await;
        assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
    };
    for by in [&asked, &reader, &late] {
        act(by, "POST", "/posts/views", &json!({"ids": [post]})).await;
    }
    ws_api::write_views(&setup.state).await;
    for (by, path) in [(&asked, &follow), (&reader, &follow), (&reader, &like)] {
        let reply = setup.call(by, "PUT", path).await;
        assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
    }

    let path = "/collaborations/requests";
    let request = |to: &Device, key: &str, figures: &Value| {
        json!({"account": hex(to.account.as_bytes()), "title": "A walk", "brief": "Ten photos.",
            "creation_key": key.repeat(16), "figures": figures})
    };
    let refused = async |figures: Value| {
        let body = request(&asked, "0a", &figures).to_string();
        let reply = setup.send(setup.signed(&sender, "POST", path, &body)).await;
        (reply.status, reply.json()["code"].clone())
    };
    let four = [&post, &quiet, &foreign, &gone];
    for ids in [json!([post, post]), json!(four), json!(["moss"])] {
        let malformed = (StatusCode::BAD_REQUEST, json!("malformed"));
        assert_eq!(refused(json!({"post_ids": ids})).await, malformed, "{ids}");
    }
    for other in [&foreign, &gone] {
        let missing = (StatusCode::NOT_FOUND, json!("post_not_found"));
        assert_eq!(refused(json!({"post_ids": [post, other]})).await, missing);
    }

    let all = request(
        &asked,
        "0a",
        &json!({"followers": true, "post_ids": [quiet, post]}),
    );
    let figures = json!({"followers": 2, "posts": [
        {"post_id": quiet, "likes": 0, "views": 0},
        {"post_id": post, "likes": 1, "views": 3},
    ]});
    assert_eq!(told(&setup, &sender, path, &all).await["figures"], figures);
    // Later numbers reach nobody, also not by a retry.
    for path in [&follow, &like] {
        assert!(setup.call(&late, "PUT", path).await.status.is_success());
    }
    assert_eq!(told(&setup, &sender, path, &all).await["figures"], figures);
    let read = async |by: &Device, list: &str| {
        let list = format!("{path}/{list}");
        setup.call(by, "GET", &list).await.json()["requests"].clone()
    };
    assert_eq!(read(&sender, "sent").await[0]["figures"], figures);
    assert_eq!(read(&asked, "received").await[0]["figures"], figures);

    // Only what was chosen goes along, and with the request it goes away.
    let one = request(&reader, "0b", &json!({"post_ids": [quiet]}));
    let one = told(&setup, &sender, path, &one).await;
    let figures = json!({"posts": [{"post_id": quiet, "likes": 0, "views": 0}]});
    assert_eq!(one["figures"], figures);
    let none = request(&sender, "0c", &json!({"followers": false}));
    takes_requests(&setup, &sender).await;
    let none = told(&setup, &late, path, &none).await;
    assert_eq!(none.get("figures"), None);
    let id = one["id"].as_str().unwrap();
    let back = setup.call(&sender, "DELETE", &format!("{path}/{id}")).await;
    assert_eq!(back.status, StatusCode::NO_CONTENT);
    let ended = read(&reader, "ended").await;
    assert_eq!(
        (&ended[0]["id"], ended[0].get("figures")),
        (&json!(id), None)
    );
    let left = "SELECT count(figures) FROM collaborations.requests";
    let left: i64 = sqlx::query_scalar(left)
        .fetch_one(setup.state.pool())
        .await
        .unwrap();
    assert_eq!(left, 1);
}

#[sqlx::test(migrations = false)]
async fn the_directory_lists_who_can_act_and_has_a_profile(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (reader, one, two) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let entry = json!({"topics": ["film"], "languages": ["de"], "work": "both"}).to_string();
    for device in [&reader, &one, &two] {
        let join = setup.signed(device, "PUT", "/collaborations/directory/entry", &entry);
        assert_eq!(setup.send(join).await.status, StatusCode::OK);
    }
    let found = async || {
        let read = setup.call(&reader, "GET", "/collaborations/directory");
        let page = read.await.json();
        let people = page["people"].as_array().unwrap().iter();
        let mut people: Vec<_> = people
            .map(|person| {
                assert_eq!(person["band"], "under_1000");
                person["account"].as_str().unwrap().to_owned()
            })
            .collect();
        people.sort_unstable();
        people
    };
    // Nobody has a profile yet.
    assert_eq!(found().await, [""; 0]);
    for (device, handle) in [(&one, "moss"), (&two, "fern")] {
        let words = json!({"handle": handle, "display_name": handle}).to_string();
        let save = setup.signed(device, "PUT", "/profiles/me", &words);
        assert_eq!(setup.send(save).await.status, StatusCode::CREATED);
    }
    let [one, two] = [one, two].map(|device| device.account);
    let mut both = [one, two].map(|account| hex(account.as_bytes()));
    let of_two = both[1].clone();
    both.sort_unstable();
    assert_eq!(found().await, both);

    let identity = IdentityDirectory::new();
    let hour = |hours: i64| {
        let at = i64::try_from(setup.now().as_secs()).unwrap() + hours * 3600;
        UnixTime::from_secs(at.unsigned_abs())
    };
    for (case, until, left) in [(1, hour(-1), &both[..]), (2, hour(1), &[of_two][..])] {
        let mut tx = pool.begin().await.unwrap();
        let suspended = identity.suspend(&mut tx, &one, [case; 16], Some(until));
        assert!(suspended.await.unwrap());
        tx.commit().await.unwrap();
        assert_eq!(found().await, left);
    }
    let words = ProfileWords {
        handle: "fern".to_owned(),
        display_name: "fern".to_owned(),
        bio: None,
        goal: None,
        links: None,
        title: None,
        legal_notice: None,
    };
    let mut tx = pool.begin().await.unwrap();
    let profiles = ProfileRecords::new();
    let withheld = profiles.withhold(&mut tx, &two, &words, &[ProfileField::Handle], [3; 16]);
    assert_eq!(withheld.await.unwrap(), [ProfileField::Handle]);
    tx.commit().await.unwrap();
    assert_eq!(found().await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn a_retry_finds_a_story_that_is_too_old_to_pass_again(pool: PgPool) {
    let clock = Arc::new(ManualClock::new(1_800_000_000));
    let keys = hub::settings(hub::certificates(1_800_000_000));
    let setup = Setup::start_manual(pool, clock.clone(), keys).await;
    let setup = setup.unwrap_or_else(|err| panic!("{err}"));
    let (first, second) = (setup.device().await, setup.device().await);
    let path = agreed(&setup, &first, &second, &["story"]).await;
    let text = StoryContent::Text(TextBlock::new("The harbour.").unwrap());
    let story = Story::new(second.account, setup.now(), text).unwrap();
    let story = URL_SAFE_NO_PAD.encode(story.sign(&second.key).unwrap().as_bytes());
    let submit = async || {
        let body = json!({ "number": 1, "part": 0, "story": story });
        let path = format!("{path}/drafts");
        let request = setup.signed(&second, "POST", &path, &body.to_string());
        setup.send(request).await
    };
    let submitted = submit().await;
    assert_eq!(submitted.status, StatusCode::CREATED);
    clock.advance(301);
    let again = submit().await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    assert_eq!(again.json(), submitted.json());
}

#[sqlx::test(migrations = false)]
async fn an_approved_draft_goes_live_and_ends_what_held_the_two(pool: PgPool) {
    let clock = Arc::new(ManualClock::new(1_800_000_000));
    let keys = hub::settings(hub::certificates(1_800_000_000));
    let setup = Setup::start_manual(pool, clock.clone(), keys).await;
    let setup = setup.unwrap_or_else(|err| panic!("{err}"));
    let (first, second) = (setup.device().await, setup.device().await);
    let path = agreed(&setup, &first, &second, &["post"]).await;
    let terms = setup.call(&first, "GET", &format!("{path}/terms")).await;
    let project = terms.json()["project"].as_str().unwrap().to_owned();
    let leave = format!("/projects/{project}/leave");
    let archive = format!("/projects/{project}/archive");
    let remove = format!(
        "/projects/{project}/members/{}",
        hex(first.account.as_bytes())
    );
    let words = vec![Block::Text(TextBlock::new("The harbour.").unwrap())];
    let post = Post::new(second.account, setup.now(), None, words).unwrap();
    let draft = post.sign(&second.key).unwrap().as_bytes().to_vec();
    let body = json!({ "number": 1, "part": 0, "post": URL_SAFE_NO_PAD.encode(&draft) });
    told(&setup, &second, &format!("{path}/drafts"), &body).await;
    let submitted = setup.now().as_secs();

    let early = publish(&setup, &second, &draft).await;
    let problem = early.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "draft_not_approved");
    for (device, method, path) in [
        (&first, "POST", &leave),
        (&second, "DELETE", &remove),
        (&second, "POST", &archive),
    ] {
        let held = setup.call(device, method, path).await;
        let problem = held.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "part_open", "{method} {path}");
    }
    let id = ContentId::of(&draft).to_text();
    let approval = format!("{path}/drafts/{id}/approval");
    let approved = setup.call(&first, "POST", &approval).await;
    assert_eq!(approved.status, StatusCode::OK);
    // The hub received the post before the phone that signed it was lost.
    let laptop = setup.second_device(&second).await;
    clock.advance(3600);
    setup.revoke(&second).await;
    let live = publish(&setup, &laptop, &draft).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    // Whoever reads it verifies it too.
    let read = async |path: String| setup.call(&first, "GET", &path).await.json();
    let account = hex(second.account.as_bytes());
    let root = read(format!("/directory/accounts/{account}/root-key")).await;
    let hub_keys = read("/directory/hub-keys".to_owned()).await;
    let mut viewer = hub::Viewer::of_test_root();
    viewer.learn(&hub_keys, setup.now()).unwrap();
    viewer.pin(&second.account, &root, setup.now()).unwrap();
    let post = read(format!("/posts/{id}")).await;
    let post = viewer.verify(&post, setup.now()).unwrap();
    let record = post.publication();
    let (received, published) = (
        record.contents().received_at().as_secs(),
        record.contents().published_at().as_secs(),
    );
    assert_eq!((received, published), (submitted, submitted + 3600));
    let parts = setup.call(&first, "GET", &format!("{path}/parts")).await;
    let shown = parts.json()["parts"][0]["drafts"][0]["live_at"].clone();
    assert_eq!(shown, published);
    let left = setup.call(&first, "POST", &leave).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn a_photo_story_runs_as_its_draft_showed_it(pool: PgPool) {
    let (setup, _hosted, _dir) = start_hosted(&pool, None).await;
    let (first, second) = (setup.device().await, setup.device().await);
    let path = agreed(&setup, &first, &second, &["story"]).await;
    // 64 pixels wide and 114 high.
    let photo = png(83 + 114 * 193 + 5, 1);
    let (grant, _) = grant(&setup, &second, &photo).await;
    upload(&setup, &grant, &photo).await;
    let at = setup.now();
    let story = async |expiry: Option<u64>| {
        let expiry = expiry.map(|days| at.saturating_add(days * DAY));
        let manifest = register(&setup, &second, &[&photo], at, expiry).await;
        let shape = AspectRatio::Portrait9x16;
        let image = ImageBlock::new(ContentId::of(&photo), shape, "The harbour.").unwrap();
        let words = StoryWords::new(WordsPlace::Top, "At dawn.").unwrap();
        let story = Story::new(second.account, at, StoryContent::Image { manifest, image });
        let story = story.unwrap().with_words(Some(words)).unwrap();
        let signed = story.sign(&second.key).unwrap();
        (signed.as_bytes().to_vec(), manifest.to_text())
    };
    let submit = async |story: &[u8]| {
        let body = json!({ "number": 1, "part": 0, "story": URL_SAFE_NO_PAD.encode(story) });
        let path = format!("{path}/drafts");
        let request = setup.signed(&second, "POST", &path, &body.to_string());
        setup.send(request).await
    };
    let (runs, _) = story(Some(1)).await;
    let (draft, manifest) = story(None).await;
    for (reply, code) in [
        (submit(&runs).await, "expiring_manifest"),
        // Nobody publishes a draft by mistake.
        (
            stories::put(&setup, &second, &draft).await,
            "lasting_manifest",
        ),
    ] {
        let problem = reply.assert_problem(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(problem["code"], code);
    }
    let submitted = submit(&draft).await;
    assert_eq!(
        submitted.status,
        StatusCode::CREATED,
        "{:?}",
        submitted.body
    );

    let id = ContentId::of(&draft).to_text();
    let read = setup
        .call(&first, "GET", &format!("{path}/drafts/{id}"))
        .await
        .json();
    assert_eq!(read["story"], URL_SAFE_NO_PAD.encode(&draft));
    let served = URL_SAFE_NO_PAD
        .decode(read["manifest"].as_str().unwrap())
        .unwrap();
    assert_eq!(ContentId::of(&served).to_text(), manifest);
    let delete = format!("/media/manifests/{manifest}");
    let kept = setup.call(&second, "DELETE", &delete).await;
    assert_eq!(kept.json()["code"], "manifest_in_use");
    let approve = format!("{path}/drafts/{id}/approval");
    let approved = setup.call(&first, "POST", &approve).await;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    // The one that runs is another envelope with other media rights.
    let beside = json!({ "draft": id });
    let live = stories::put_with(&setup, &second, &runs, beside.clone()).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    let (again, _) = story(Some(1)).await;
    let again = stories::put_with(&setup, &second, &again, beside).await;
    let problem = again.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "draft_not_approved");
    // The draft stays for both, also when the story has ended.
    let read = setup
        .call(&first, "GET", &format!("{path}/drafts/{id}"))
        .await;
    assert_eq!(read.json()["story"], URL_SAFE_NO_PAD.encode(&draft));
    let parts = setup.call(&first, "GET", &format!("{path}/parts")).await;
    assert!(parts.json()["parts"][0]["drafts"][0]["live_at"].is_u64());

    // What a moderator reads of it in a report of the request.
    let request = path.trim_start_matches("/collaborations/requests/");
    let request = ws_core::parse_hex(request.as_bytes()).unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let reported = RequestRecords.reported_request(&mut conn, &request, &first.account, false);
    let words = reported.await.unwrap().unwrap().words;
    assert_eq!(words.drafts, ["The harbour.\nAt dawn."]);
}

/// The media module takes a longer video for a manifest that lasts, since a post
/// may show it. So the draft of a story has the limit of a story by itself.
#[sqlx::test(migrations = false)]
async fn a_video_in_the_draft_of_a_story_plays_for_a_minute_at_most(pool: PgPool) {
    let (mut setup, hosted, _dir) = start_hosted(&pool, None).await;
    let state = setup.state.clone().with_extension(VideoStories::On);
    let limits = ws_api::config::Limits {
        rate: ws_api::config::RateLimits::off(),
        ..Default::default()
    };
    let app = ws_api::app(&ws_app::registry().unwrap(), state, limits).unwrap();
    setup.app = ws_api::mount_storage(app, hosted.router.clone());
    let (first, second) = (setup.device().await, setup.device().await);
    let path = agreed(&setup, &first, &second, &["story"]).await;
    // 9:16, as the film.
    let poster = png(22_090, 1);
    let film = include_bytes!("../../../crates/ws-video/tests/fixtures/portrait.mp4");
    let (film, shown) = video(film, &poster);
    let files: [(&[u8], MediaType); 2] = [(&film, MediaType::Mp4), (&poster, MediaType::Png)];
    for file in files {
        let (grant, _) = grant_of(&setup, &second, file).await;
        upload(&setup, &grant, file.0).await;
    }
    let scan = format!("/media/scans/16/{}", ContentId::of(&film).to_text());
    let asked = setup.call(&second, "PUT", &scan).await;
    assert!(asked.status.is_success(), "{:?}", asked.body);
    while matches!(ws_media::scan_next_video(&setup.state).await, Ok(Some(_))) {}
    let at = setup.now();
    let manifest = register_files(&setup, &second, &files, at, None).await;

    let submit = async |millis: u32| {
        let millis = NonZeroU32::new(millis).unwrap();
        let (file, poster) = (shown.original(), shown.poster());
        let video = VideoBlock::new(file, shown.size(), millis, poster, "Rain.").unwrap();
        let story = Story::new(second.account, at, StoryContent::Video { manifest, video });
        let story = story.unwrap().sign(&second.key).unwrap();
        let story = URL_SAFE_NO_PAD.encode(story.as_bytes());
        let body = json!({ "number": 1, "part": 0, "story": story }).to_string();
        let request = setup.signed(&second, "POST", &format!("{path}/drafts"), &body);
        setup.send(request).await
    };
    // The length that the story states counts, before that of the file.
    for (millis, code) in [(60_001, "video_too_long"), (60_000, "duration_mismatch")] {
        let refused = submit(millis).await;
        let problem = refused.assert_problem(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(problem["code"], code);
    }
    let submitted = submit(shown.duration_ms().get()).await;
    assert_eq!(
        submitted.status,
        StatusCode::CREATED,
        "{:?}",
        submitted.body
    );
}
