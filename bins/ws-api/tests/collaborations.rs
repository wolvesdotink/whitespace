//! Two people who agree on terms, over the hub with every module: the
//! signatures verify against the device keys the identity module holds, and
//! the second one makes a project in the projects module. And what each of the
//! two learns of the other in their notifications. And the figures that a
//! sender attaches and those of a part, from the social and the posts module,
//! and the directory
//! with the accounts, profiles and followers of the hub.

use crate::common;

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::pin::pin;
use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::hub::{DIRECTORY_SEED, MEDIA_SEED, list, unb64};
use common::images::{know, png};
use common::notifications::{self, a_minute_later};
use common::recordings::{sound, video, viewer};
use common::relay::{self, PhotoNode, move_photos, relay_from};
use common::reports::{Site, removed};
use common::storage::{
    delete_unposted, grant, grant_of, photo_post, register, register_files, start_hosted, upload,
    upload_and_register,
};
use common::stories::{self, DAY};
use common::{Reply, hub, run_outbox};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::hosted::Hosted;
use ws_collaborations::{DraftRecords, RequestRecords};
use ws_core::{
    AccountSuspension, CollaborationDrafts, CollaborationRequests, ProfileField, ProfileWords,
    PublishedProfiles,
};
use ws_directory::CertificateFile;
use ws_identity::IdentityDirectory;
use ws_identity::ManualClock;
use ws_profiles::ProfileRecords;
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::figures::SignedFiguresRecord;
use ws_protocol::post::{
    AspectRatio, Block, DirectoryAnswers, ImageBlock, KeyStatus, Post, TextBlock, VideoBlock,
};
use ws_protocol::story::{Story, StoryContent, StoryWords, WordsPlace};
use ws_protocol::terms::{PartKind, Side, Terms, TermsSignature};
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
    agree(setup, [first, second], &path, &words).await;
    path
}

/// The first of `sides` writes the version `words` of the terms, and both sign
/// it.
async fn agree(setup: &Setup, sides: [&Device; 2], path: &str, words: &Value) {
    let mut terms = told(setup, sides[0], &format!("{path}/terms"), words).await;
    for (device, side) in sides.into_iter().zip([Side::First, Side::Second]) {
        terms = sign(setup, device, side, path, &terms).await;
    }
    assert_eq!(terms["holds"], words["number"]);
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

/// The second of `sides` submits a post with `text` for the part `part` of the
/// request at `path`, the first approves it, and it goes live. Returns its id.
async fn delivered(
    setup: &Setup,
    [other, author]: [&Device; 2],
    path: &str,
    (part, text): (u32, &str),
) -> String {
    let text = Block::Text(TextBlock::new(text).unwrap());
    let post = Post::new(author.account, setup.now(), None, vec![text]).unwrap();
    let post = post.sign(&author.key).unwrap().as_bytes().to_vec();
    let draft = json!({ "number": 1, "part": part, "post": URL_SAFE_NO_PAD.encode(&post) });
    told(setup, author, &format!("{path}/drafts"), &draft).await;
    let id = ContentId::of(&post).to_text();
    let early = format!("{path}/drafts/{id}/figures");
    let early = setup.call(author, "POST", &early).await.json();
    assert_eq!(early["code"], "draft_not_found");
    let approve = format!("{path}/drafts/{id}/approval");
    let approved = setup.call(other, "POST", &approve).await;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    let live = publish(setup, author, &post).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    id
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
    // Its photo stays while it waits, and a manifest that nobody used goes.
    let ends = setup.now().saturating_add(DAY);
    register(&setup, &second, &[&photo], setup.now(), Some(ends)).await;
    assert_eq!(delete_unposted(&setup).await, 1);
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

/// How many transactions wait for a lock.
async fn waiting(pool: &PgPool) -> i64 {
    let waiting = "SELECT count(*) FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock'";
    sqlx::query_scalar(waiting).fetch_one(pool).await.unwrap()
}

/// A collaboration on a hub with a clock, whose media key may sign for 80 days.
struct Shared {
    setup: Setup,
    clock: Arc<ManualClock>,
    start: u64,
    /// The side that reads, and the one that delivers all parts.
    sides: [Device; 2],
    path: String,
}

impl Shared {
    async fn start(pool: PgPool, kinds: &[&str]) -> Self {
        let start = 2_000_000_000;
        let certificate = |name: &str, seed, role, days| CertificateFile {
            name: name.to_owned(),
            bytes: hub::certificate(seed, role, start, start + days * DAY, HubKeyState::Active),
        };
        let settings = hub::settings(vec![
            certificate("media.cert", &MEDIA_SEED, HubKeyRole::Media, 80),
            certificate("directory.cert", &DIRECTORY_SEED, HubKeyRole::Directory, 90),
        ]);
        let clock = Arc::new(ManualClock::new(start));
        let setup = Setup::start_manual(pool, clock.clone(), settings).await;
        let setup = setup.unwrap_or_else(|err| panic!("{err}"));
        let sides = [setup.device().await, setup.device().await];
        let path = agreed(&setup, &sides[0], &sides[1], kinds).await;
        Self {
            setup,
            clock,
            start,
            sides,
            path,
        }
    }

    async fn deliver(&self, part: u32, text: &str) -> String {
        let [other, author] = &self.sides;
        delivered(&self.setup, [other, author], &self.path, (part, text)).await
    }

    /// Both sides agree on the version `number`, which has the same parts.
    async fn agree(&self, number: u32, shares: bool) {
        let [first, second] = &self.sides;
        let path = format!("{}/terms", self.path);
        let bytes =
            self.setup.call(first, "GET", &path).await.json()["versions"][0]["terms"].clone();
        let terms = URL_SAFE_NO_PAD.decode(bytes.as_str().unwrap()).unwrap();
        let terms = Terms::from_bytes(&terms).unwrap();
        let parts = terms.fields().parts.iter().map(|part| {
            let kind = match part.kind {
                PartKind::Post => "post",
                PartKind::Story => "story",
            };
            json!({ "kind": kind, "by": "second", "shows": part.shows, "last_day": part.last_day })
        });
        let words = json!({
            "number": number, "owner": "second", "answer_days": 7, "change_rounds": 2,
            "public_days": 90, "shares_figures": shares, "title": "Harbour", "agreed": "",
            "parts": parts.collect::<Vec<_>>(), "note": "",
        });
        agree(&self.setup, [first, second], &self.path, &words).await;
    }

    /// `device` shares the figures of `post`: the code of the refusal, if any.
    async fn share(&self, device: &Device, post: &str) -> Option<String> {
        let path = format!("{}/drafts/{post}/figures", self.path);
        let code = &self.setup.call(device, "POST", &path).await.json()["code"];
        code.as_str().map(str::to_owned)
    }

    /// The worker looks for figures, `days` after the start.
    async fn round(&self, days: u64) {
        self.clock.set(self.start + days * DAY);
        let round = ws_collaborations::take_figures(&self.setup.state);
        round.await.unwrap();
    }

    /// When the hub takes the figures of the part `part`, and the likes, the
    /// views and the day after the start in the record it signed, as the side
    /// that did not deliver it reads both.
    async fn figures(&self, part: usize) -> (Option<u64>, Option<(u64, u64, u64)>) {
        let parts = format!("{}/parts", self.path);
        let parts = self.setup.call(&self.sides[0], "GET", &parts).await.json();
        let draft = &parts["parts"][part]["drafts"][0];
        let day = |at: u64| (at - self.start) / DAY;
        let record = draft["figures_record"].as_str().map(|record| {
            let directory = DirectoryAnswers::from_hub_records()
                .with_hub_media_key(self.setup.media_key.verifying_key(), KeyStatus::Active);
            let post = ContentId::from_text(draft["id"].as_str().unwrap()).unwrap();
            let of = (&post, &self.sides[1].account);
            let record = URL_SAFE_NO_PAD.decode(record).unwrap();
            let record = SignedFiguresRecord::from_bytes(&record).unwrap();
            let record = record.verify(&directory, of, self.setup.now()).unwrap();
            let record = record.contents();
            (
                record.likes(),
                record.views(),
                day(record.taken_at().as_secs()),
            )
        });
        (draft["figures_due"].as_u64().map(day), record)
    }

    /// `device` views and likes `post`.
    async fn like(&self, device: &Device, post: &str) {
        self.like_one(device, ("posts", "post-likes"), post).await;
    }

    /// `device` views and likes `id`, one of the posts or of the stories.
    async fn like_one(&self, device: &Device, (views, likes): (&str, &str), id: &str) {
        let view = json!({"ids": [id]}).to_string();
        let view = self
            .setup
            .signed(device, "POST", &format!("/{views}/views"), &view);
        assert!(self.setup.send(view).await.status.is_success());
        ws_api::write_views(&self.setup.state).await;
        let like = format!("/social/{likes}/{id}");
        let like = self.setup.call(device, "PUT", &like).await;
        assert!(like.status.is_success(), "{:?}", like.body);
    }

    /// The author submits a story for the part `part` of the version `number`, the
    /// other side approves it, and it runs. Returns the id of the story, which is
    /// not that of the draft.
    async fn run_story(&self, number: u32, part: u32, text: &str) -> String {
        let [other, author] = &self.sides;
        let now = self.setup.now().as_secs();
        let story = |at| {
            let text = StoryContent::Text(TextBlock::new(text).unwrap());
            stories::signed(author, at, text)
        };
        let (draft, runs) = (story(now - 1), story(now));
        let body =
            json!({ "number": number, "part": part, "story": URL_SAFE_NO_PAD.encode(&draft) });
        told(&self.setup, author, &format!("{}/drafts", self.path), &body).await;
        let draft = stories::id(&draft);
        let approve = format!("{}/drafts/{draft}/approval", self.path);
        let approved = self.setup.call(other, "POST", &approve).await;
        assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
        let live = stories::put_with(&self.setup, author, &runs, json!({ "draft": draft })).await;
        assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
        stories::id(&runs)
    }

    /// The worker removes the stories that ended by `days` after the start.
    async fn end_stories(&self, days: u64) -> u64 {
        self.clock.set(self.start + days * DAY);
        let removed = ws_stories::remove_ended_now(&self.setup.state).await;
        removed.unwrap()
    }

    /// A moderator withholds `post`, or puts it back.
    async fn withhold(&self, post: &str, withheld: bool) {
        let post = ContentId::from_text(post).unwrap();
        sqlx::query("UPDATE posts.posts SET withheld_by = $2 WHERE post_id = $1")
            .bind(&post.to_bytes()[..])
            .bind(withheld.then_some(&[7u8; 16][..]))
            .execute(self.setup.state.pool())
            .await
            .unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn a_side_shares_the_figures_of_its_part_once(pool: PgPool) {
    let shared = Shared::start(pool, &["post"; 3]).await;
    let [other, author] = &shared.sides;
    let post = shared.deliver(0, "Moss.").await;
    let deleted = shared.deliver(1, "Fern.").await;
    let withheld = shared.deliver(2, "Bark.").await;
    shared.like(other, &post).await;
    let refused = |code: &str| Some(code.to_owned());
    assert_eq!(shared.share(other, &post).await, refused("draft_not_found"));
    assert_eq!(shared.figures(0).await, (None, None));
    assert_eq!(shared.share(author, &post).await, None);
    assert_eq!(shared.figures(0).await, (None, Some((1, 1, 0))));
    // Later numbers reach nobody.
    let late = shared.setup.device().await;
    shared.like(&late, &post).await;
    assert_eq!(shared.share(author, &post).await, None);

    shared.withhold(&withheld, true).await;
    for post in [&post, &deleted] {
        let path = format!("/posts/{post}");
        let gone = shared.setup.call(author, "DELETE", &path).await;
        assert_eq!(gone.status, StatusCode::NO_CONTENT);
    }
    for post in [&deleted, &withheld] {
        assert_eq!(shared.share(author, post).await, refused("post_not_found"));
    }
    // Terms that share the figures come too late for this part.
    shared.agree(2, true).await;
    shared.round(7).await;
    assert_eq!(shared.figures(0).await, (None, Some((1, 1, 0))));
    // While the hub's key may not sign, both read their parts without the record.
    shared.clock.set(shared.start + 80 * DAY);
    let parts = format!("{}/parts", shared.path);
    let parts = shared.setup.call(other, "GET", &parts).await.json();
    let part = &parts["parts"][0]["drafts"][0];
    assert_eq!(part["figures_at"], shared.start);
    assert_eq!(part["figures_record"], Value::Null);
}

#[sqlx::test(migrations = false)]
async fn the_hub_takes_the_figures_that_the_terms_share_after_a_week(pool: PgPool) {
    let shared = Shared::start(pool.clone(), &["post"; 4]).await;
    let [other, author] = &shared.sides;
    let mut posts = Vec::new();
    for (part, text) in (0..).zip(["Moss.", "Fern.", "Bark.", "Root."]) {
        posts.push(shared.deliver(part, text).await);
    }
    for post in &posts[1..3] {
        shared.withhold(post, true).await;
    }
    shared.agree(2, true).await;
    shared.like(other, &posts[0]).await;
    // Its author does not choose the day.
    let refused = shared.share(author, &posts[0]).await;
    assert_eq!(refused.as_deref(), Some("figures_agreed"));
    shared.round(6).await;
    assert_eq!(shared.figures(0).await, (Some(7), None));
    // The sides agree otherwise, and once more.
    shared.agree(3, false).await;
    shared.round(7).await;
    assert_eq!(shared.figures(0).await, (None, None));
    shared.agree(4, true).await;
    // The author of the fourth part came first by a moment.
    let mut tx = pool.begin().await.unwrap();
    let lock = "SELECT 1 FROM collaborations.requests FOR UPDATE";
    sqlx::query(lock).execute(&mut *tx).await.unwrap();
    let mut round = pin!(shared.round(8));
    loop {
        tokio::select! {
            () = &mut round => panic!("the round waited for nobody"),
            waiters = waiting(&pool) => if waiters > 0 { break },
        }
    }
    let post = ContentId::from_text(&posts[3]).unwrap();
    let share = "UPDATE collaborations.drafts SET figures_due = NULL, figures_at = live_at,
                 likes = 5, views = 6 WHERE content_id = $1";
    let share = sqlx::query(share).bind(post.to_bytes().to_vec());
    share.execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    round.await;
    assert_eq!(shared.figures(0).await, (None, Some((1, 1, 8))));
    assert_eq!(shared.figures(3).await, (None, Some((5, 6, 0))));

    // A moderator puts one post back, and the other never.
    assert_eq!(shared.figures(1).await, (Some(9), None));
    shared.withhold(&posts[1], false).await;
    for days in 9..60 {
        shared.round(days).await;
    }
    assert_eq!(shared.figures(1).await, (None, Some((0, 0, 9))));
    assert_eq!(shared.figures(2).await, (None, None));
}

#[sqlx::test(migrations = false)]
async fn the_hub_takes_the_figures_of_a_story_when_it_ends(pool: PgPool) {
    let shared = Shared::start(pool.clone(), &["story"; 4]).await;
    let [other, author] = &shared.sides;
    let of_stories = ("stories", "story-likes");
    // The terms do not share these, and share them too late.
    let early = shared.run_story(1, 0, "Moss.").await;
    shared.like_one(other, of_stories, &early).await;
    assert_eq!(shared.figures(0).await, (None, None));
    assert_eq!(shared.end_stories(1).await, 1);
    shared.agree(2, true).await;
    assert_eq!(shared.figures(0).await, (None, None));

    let story = shared.run_story(2, 1, "Fern.").await;
    let withheld = shared.run_story(2, 2, "Bark.").await;
    let deleted = shared.run_story(2, 3, "Root.").await;
    for story in [&story, &withheld, &deleted] {
        shared.like_one(other, of_stories, story).await;
    }
    let withheld = ContentId::from_text(&withheld).unwrap();
    sqlx::query("UPDATE stories.stories SET withheld_by = $2 WHERE story_id = $1")
        .bind(&withheld.to_bytes()[..])
        .bind(&[7u8; 16][..])
        .execute(&pool)
        .await
        .unwrap();
    let path = format!("/stories/{deleted}");
    let gone = shared.setup.call(author, "DELETE", &path).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    // The task for posts leaves it alone.
    shared.round(2).await;
    assert_eq!(shared.figures(1).await, (Some(2), None));
    assert_eq!(shared.end_stories(2).await, 3);
    assert_eq!(shared.figures(1).await, (None, Some((1, 1, 2))));
    for part in [0, 2, 3] {
        assert_eq!(shared.figures(part).await, (None, None), "part {part}");
    }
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
    let profiles = ProfileRecords::new(ws_moderation::Cases);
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
    // Only the photo of the refused story goes, not that of the draft or of the
    // one that runs.
    assert_eq!(delete_unposted(&setup).await, 1);
    let parts = setup.call(&first, "GET", &format!("{path}/parts")).await;
    assert!(parts.json()["parts"][0]["drafts"][0]["live_at"].is_u64());

    // What a moderator reads of it in a report of the request.
    let request = path.trim_start_matches("/collaborations/requests/");
    let request = ws_core::parse_hex(request.as_bytes()).unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let reported = RequestRecords.reported_request(&mut conn, &request, &first.account, false);
    let words = reported.await.unwrap().unwrap().words;
    assert_eq!(words.drafts, ["The harbour.\nAt dawn."]);
    // Its author finds them beside the signed bytes, of the draft and the story.
    let (_, bundle) = setup.export(&second).await;
    let bundle = String::from_utf8(bundle.unwrap()).unwrap();
    let said = bundle.matches(r#""words":["The harbour.","At dawn."]"#);
    assert_eq!(said.count(), 2);
}

/// The photo of a story that staff removed is not served through its draft
/// either, also when the story ended before the decision. The words of the draft
/// stay, and a reversal brings the photo back.
#[sqlx::test(migrations = false)]
async fn the_draft_of_a_story_that_staff_removed_shows_its_words_alone(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let (setup, first, second) = (&site.setup, &site.reporter, &site.owner);
    let path = agreed(setup, first, second, &["story"]).await;
    // 64 pixels wide and 114 high.
    let photo = png(83 + 114 * 193 + 5, 1);
    let (grant, _) = grant(setup, second, &photo).await;
    upload(setup, &grant, &photo).await;
    let at = setup.now();
    let story = async |expiry: Option<UnixTime>| {
        let manifest = register(setup, second, &[&photo], at, expiry).await;
        let shape = AspectRatio::Portrait9x16;
        let image = ImageBlock::new(ContentId::of(&photo), shape, "The harbour.").unwrap();
        stories::signed(
            second,
            at.as_secs(),
            StoryContent::Image { manifest, image },
        )
    };
    let (draft, runs) = (story(None).await, story(Some(at.saturating_add(DAY))).await);
    let body = json!({ "number": 1, "part": 0, "story": URL_SAFE_NO_PAD.encode(&draft) });
    told(setup, second, &format!("{path}/drafts"), &body).await;
    let id = stories::id(&draft);
    let approve = format!("{path}/drafts/{id}/approval");
    let approved = setup.call(first, "POST", &approve).await;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    let live = stories::put_with(setup, second, &runs, json!({ "draft": id })).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);

    let author = hex(second.account.as_bytes());
    let content = json!({ "kind": "story", "story_id": stories::id(&runs), "author": author });
    let named = json!({ "story_id": stories::id(&runs) });
    let case = site.case_of(named, content).await;
    let ends = "UPDATE stories.stories SET published_at = published_at - 86400";
    sqlx::query(ends).execute(&pool).await.unwrap();
    ws_stories::remove_ended_now(&setup.state).await.unwrap();
    // Whether the hub's storage serves the photo, and whether the relay would
    // ask a node for it.
    let served = async || {
        site.run_outbox().await;
        let renewal = ws_media::renew_leases(&setup.state).await;
        assert!(renewal.is_ok_and(|report| report.failed == 0));
        let object = ContentId::of(&photo).to_text();
        let object = common::get(&format!("/hosted-storage/v1/objects/{object}"));
        let object = setup.send(object).await.status == StatusCode::OK;
        let mut conn = pool.acquire().await.unwrap();
        let draft = ContentId::of(&draft);
        let author = DraftRecords.draft_author(&setup.state, &mut conn, &draft, &first.account);
        (object, author.await.unwrap().is_some())
    };
    assert_eq!(served().await, (true, true));
    site.decide(&case, removed()).await;
    assert_eq!(served().await, (false, false));
    let words = format!("{path}/drafts/{id}");
    let words = setup.call(first, "GET", &words).await.json();
    assert_eq!(words["story"], URL_SAFE_NO_PAD.encode(&draft));
    site.reverse(second, json!({ "case_id": case }), None).await;
    assert_eq!(served().await, (true, true));
}

/// Once staff removed the request, nobody gets the files of a draft any more, also
/// not at the address in the hub's storage: a video, its picture and what plays it. A
/// photo that something else shows goes on: another post of the author, and a part
/// that is live as a post or a story. A reversal brings all back. No order of an authority names a request, so no removal of one is
/// silent.
#[sqlx::test(migrations = false)]
async fn a_removed_request_takes_the_files_of_its_drafts_along(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let (setup, first, second) = (&site.setup, &site.reporter, &site.owner);
    let path = agreed(setup, first, second, &["post", "post", "post", "story"]).await;
    let at = setup.now();
    let (files, film, _) = filmed(setup, second).await;
    // 64 pixels wide, and as high or 114 for the story.
    let photos = [(64, 2), (64, 3), (114, 4)];
    let photos = photos.map(|(rows, seed)| png(83 + rows * 193 + 5, seed));
    for photo in &photos {
        let (grant, _) = grant(setup, second, photo).await;
        upload(setup, &grant, photo).await;
    }
    let post = async |photo: &Vec<u8>| {
        let manifest = register(setup, second, &[photo], at, None).await;
        let image = ImageBlock::new(ContentId::of(photo), AspectRatio::Square, "Rain.").unwrap();
        let post = Post::new(
            second.account,
            at,
            Some(manifest),
            vec![Block::Image(image)],
        );
        post.unwrap().sign(&second.key).unwrap().as_bytes().to_vec()
    };
    let story = async |expiry: Option<UnixTime>| {
        let manifest = register(setup, second, &[&photos[2]], at, expiry).await;
        let shape = AspectRatio::Portrait9x16;
        let image = ImageBlock::new(ContentId::of(&photos[2]), shape, "Rain.").unwrap();
        let image = StoryContent::Image { manifest, image };
        stories::signed(second, at.as_secs(), image)
    };
    let submit = async |part: u32, kind: &str, draft: &[u8]| {
        let mut body = json!({ "number": 1, "part": part });
        body[kind] = json!(URL_SAFE_NO_PAD.encode(draft));
        told(setup, second, &format!("{path}/drafts"), &body).await;
    };
    let approve = async |draft: &[u8]| {
        let approve = format!("{path}/drafts/{}/approval", ContentId::of(draft).to_text());
        let approved = setup.call(first, "POST", &approve).await;
        assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    };
    let of_film = files[..2].iter();
    let of_film: Vec<_> = of_film.map(|(bytes, kind)| (&bytes[..], *kind)).collect();
    let manifest = register_files(setup, second, &of_film, at, None).await;
    let video = Post::new(second.account, at, Some(manifest), vec![Block::Video(film)]);
    let video = video.unwrap().sign(&second.key).unwrap();
    submit(0, "post", video.as_bytes()).await;
    let played = plays(setup, &path, first, second, video.as_bytes()).await;
    let of_film = of_film
        .iter()
        .map(|(bytes, _)| ContentId::of(bytes).to_text());
    let of_film: Vec<_> = of_film.chain(played.into_values().flatten()).collect();
    submit(1, "post", &post(&photos[0]).await).await;
    photo_post(setup, second, &photos[0]).await;
    let part = post(&photos[1]).await;
    submit(2, "post", &part).await;
    approve(&part).await;
    let published = publish(setup, second, &part).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    let (draft, runs) = (story(None).await, story(Some(at.saturating_add(DAY))).await);
    submit(3, "story", &draft).await;
    approve(&draft).await;
    let ran = stories::put_with(
        setup,
        second,
        &runs,
        json!({ "draft": stories::id(&draft) }),
    );
    let ran = ran.await;
    assert_eq!(ran.status, StatusCode::CREATED, "{:?}", ran.body);

    let request = path.trim_start_matches("/collaborations/requests/");
    let named = json!({ "collaboration_request_id": request });
    let order = json!({"kind": "content", "authority": "Office", "country": "DE",
        "cross_border": false, "reference": "AO-1", "legal_basis": "Section 95a",
        "received_at": at.as_secs(), "category": "hate", "territory": "Germany",
        "redress": "An action within a month"});
    for (of, status) in [
        (
            json!({ "story_id": stories::id(&runs) }),
            StatusCode::CREATED,
        ),
        (named.clone(), StatusCode::BAD_REQUEST),
    ] {
        let silent_until = at.as_secs() + 9 * DAY;
        let order = json!({"order": order, "content": [of], "silent_until": silent_until});
        let entered = site.try_staff("POST", "/moderation/orders", Some(order));
        assert_eq!(entered.await.0, status);
    }
    let author = hex(second.account.as_bytes());
    let content = json!({"kind": "request", "author": author, "collaboration_request_id": request});
    let case = site.case_of(named, content).await;

    let photos = photos.map(|photo| ContentId::of(&photo).to_text());
    // Of the film, its picture and its pieces, and of the photos.
    let stand = async || {
        site.run_outbox().await;
        let renewal = ws_media::renew_leases(&setup.state).await;
        assert!(renewal.is_ok_and(|report| report.failed == 0));
        (served(setup, &of_film).await, served(setup, &photos).await)
    };
    let all = |served: bool| vec![served; of_film.len()];
    assert!(of_film.len() > 2);
    assert_eq!(stand().await, (all(true), vec![true; 3]));
    site.decide(&case, removed()).await;
    assert_eq!(stand().await, (all(false), vec![true; 3]));
    site.reverse(second, json!({ "case_id": case }), None).await;
    assert_eq!(stand().await, (all(true), vec![true; 3]));
}

/// Lets a hub with the storage `hosted` take videos in stories.
fn takes_video_stories(setup: &mut Setup, hosted: &Hosted) {
    let state = setup.state.clone().with_extension(VideoStories::On);
    let limits = ws_api::config::Limits {
        rate: ws_api::config::RateLimits::off(),
        ..Default::default()
    };
    let app = ws_api::app(&ws_app::registry().unwrap(), state, limits).unwrap();
    setup.app = ws_api::mount_storage(app, hosted.router.clone());
}

/// A film of 9:16, its poster and a file of sound of `device`, which the hub has
/// and scanned, and the blocks of the film and of the sound.
async fn filmed(setup: &Setup, device: &Device) -> ([(Vec<u8>, MediaType); 3], VideoBlock, Block) {
    let poster = png(22_090, 1);
    let film = include_bytes!("../../../crates/ws-video/tests/fixtures/portrait.mp4");
    let song = include_bytes!("../../../crates/ws-video/tests/fixtures/sound.m4a");
    let ((film, shows), (song, plays)) = (video(film, &poster), sound(song));
    let files = [
        (film, MediaType::Mp4),
        (poster, MediaType::Png),
        (song, MediaType::AudioMp4),
    ];
    for (bytes, kind) in &files {
        let (grant, _) = grant_of(setup, device, (bytes, *kind)).await;
        upload(setup, &grant, bytes).await;
        if *kind != MediaType::Png {
            let scan = ContentId::of(bytes).to_text();
            let scan = format!("/media/scans/{}/{scan}", kind.code());
            let asked = setup.call(device, "PUT", &scan).await;
            assert!(asked.status.is_success(), "{:?}", asked.body);
        }
    }
    while matches!(ws_media::scan_next_video(&setup.state).await, Ok(Some(_))) {}
    (files, shows, plays)
}

/// The draft `draft` of the request at `path`, as the hub answers it to `by`.
async fn read_draft(setup: &Setup, path: &str, by: &Device, draft: &[u8]) -> Value {
    let path = format!("{path}/drafts/{}", ContentId::of(draft).to_text());
    setup.call(by, "GET", &path).await.json()
}

/// The playlists and pieces that `by` plays, by each original of the draft of
/// `author`.
async fn plays(
    setup: &Setup,
    path: &str,
    by: &Device,
    author: &Device,
    draft: &[u8],
) -> BTreeMap<ContentId, Vec<String>> {
    let read = read_draft(setup, path, by, draft).await;
    let directory = &read["directory"];
    let viewer = viewer(setup, author, &directory["hub_key_certificates"]).await;
    let played = read["derivations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|derived| {
            let source = ContentId::from_text(derived["source"].as_str().unwrap()).unwrap();
            let objects = viewer.verify_draft_derivation(
                draft,
                read["story"].is_string(),
                &unb64(&read["manifest"]),
                read["manifest_received_at"].as_u64().unwrap(),
                list(&directory["key_standings"]),
                &ContentId::of(draft).to_bytes(),
                author.account.as_bytes(),
                read["submitted_at"].as_u64().unwrap(),
                &source.to_bytes(),
                &unb64(&derived["derivation"]),
                setup.now().as_secs(),
            );
            let objects = objects.unwrap_or_else(|err| panic!("{err}"));
            let objects = objects.into_iter().map(|object| object.content_id);
            (source, objects.collect())
        });
    played.collect()
}

/// Whether the hub's storage serves each of `objects`.
async fn served(setup: &Setup, objects: &[String]) -> Vec<bool> {
    let mut served = Vec::new();
    for object in objects {
        let object = common::get(&format!("/hosted-storage/v1/objects/{object}"));
        served.push(setup.send(object).await.status == StatusCode::OK);
    }
    served
}

/// Both sides play the videos and sounds of a draft before it is live, from what
/// the hub signed for it. Of a draft with a picture that a list knows the other
/// side plays nothing and reads the same as if staff had delisted the picture, and
/// its author learns nothing of the list. Once an authority has the story of a part
/// removed in silence, nobody gets the files of its draft, and both read of it what
/// they read before.
#[sqlx::test(migrations = false)]
async fn both_sides_play_a_draft_before_it_is_live(pool: PgPool) {
    let (mut site, hosted, _dir) = Site::start_hosted(&pool).await;
    takes_video_stories(&mut site.setup, &hosted);
    let (setup, first, second) = (&site.setup, &site.reporter, &site.owner);
    let path = agreed(setup, first, second, &["post", "story"]).await;
    let (files, film, song) = filmed(setup, second).await;
    let files = files
        .each_ref()
        .map(|(bytes, kind)| (bytes.as_slice(), *kind));
    let at = setup.now();
    // Beside the sound, so that nothing of the story is in the post.
    let photo = png(83 + 64 * 193 + 5, 2);
    let (grant, _) = grant(setup, second, &photo).await;
    upload(setup, &grant, &photo).await;
    let of_post = [(photo.as_slice(), MediaType::Png), files[2]];
    let manifest = register_files(setup, second, &of_post, at, None).await;
    let image = ImageBlock::new(ContentId::of(&photo), AspectRatio::Square, "Rain.").unwrap();
    let blocks = vec![Block::Image(image), song];
    let post = Post::new(second.account, at, Some(manifest), blocks).unwrap();
    let post = post.sign(&second.key).unwrap().as_bytes().to_vec();
    let story = async |expiry: Option<UnixTime>| {
        let manifest = register_files(setup, second, &files[..2], at, expiry).await;
        let video = film.clone();
        stories::signed(
            second,
            at.as_secs(),
            StoryContent::Video { manifest, video },
        )
    };
    let (story, runs) = (story(None).await, story(Some(at.saturating_add(DAY))).await);
    for (part, kind, draft) in [(0, "post", &post), (1, "story", &story)] {
        let mut body = json!({ "number": 1, "part": part });
        body[kind] = json!(URL_SAFE_NO_PAD.encode(draft));
        told(setup, second, &format!("{path}/drafts"), &body).await;
    }

    let [film, poster, song] = files.map(|(bytes, _)| ContentId::of(bytes));
    let mut of_story = vec![poster.to_text()];
    for (draft, original) in [(&post, song), (&story, film)] {
        let played = plays(setup, &path, first, second, draft).await;
        assert_eq!(plays(setup, &path, second, second, draft).await, played);
        assert_eq!(played.keys().collect::<Vec<_>>(), [&original]);
        let pieces = played.into_values().flatten().collect::<Vec<_>>();
        assert!(!served(setup, &pieces).await.contains(&false));
        if original == film {
            of_story.extend(pieces);
        }
    }

    let id = stories::id(&story);
    let approve = format!("{path}/drafts/{id}/approval");
    let approved = setup.call(first, "POST", &approve).await;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    let live = stories::put_with(setup, second, &runs, json!({ "draft": id })).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    let author = hex(second.account.as_bytes());
    let content = json!({ "kind": "story", "story_id": stories::id(&runs), "author": author });
    let named = json!({ "story_id": stories::id(&runs) });
    let case = site.case_of(named.clone(), content).await;
    // What each side reads, without where to load what plays.
    let words = async || {
        let mut words = [
            read_draft(setup, &path, first, &story).await,
            read_draft(setup, &path, second, &story).await,
        ];
        for read in &mut words {
            for derived in read["derivations"].as_array_mut().unwrap() {
                derived["locations"].take();
            }
        }
        words
    };
    let before = words().await;
    assert!(!served(setup, &of_story).await.contains(&false));
    let order = json!({"kind": "content", "authority": "Office", "country": "DE",
        "cross_border": false, "reference": "AO-1", "legal_basis": "Section 95a",
        "received_at": at.as_secs(), "category": "hate", "territory": "Germany",
        "redress": "An action within a month"});
    let silent_until = at.as_secs() + 9 * DAY;
    let order = json!({"order": order, "content": [named], "silent_until": silent_until});
    site.staff("POST", "/moderation/orders", Some(order)).await;
    let decided = json!({"outcome": "removed", "ground": "illegal", "law": "Section 95a",
        "explanation": "It calls for violence."});
    let decided = site.decide(&case, decided).await;
    assert_eq!(decided["silent"], true);
    site.run_outbox().await;
    assert!(!served(setup, &of_story).await.contains(&true));
    let renewal = ws_media::renew_leases(&setup.state).await;
    assert!(renewal.is_ok_and(|report| report.failed == 0));
    assert_eq!(words().await, before);

    know(&pool, &photo).await;
    assert_eq!(plays(setup, &path, second, second, &post).await.len(), 1);
    let listed = read_draft(setup, &path, first, &post).await;
    assert_eq!(listed["derivations"], json!([]));
    let delist =
        "INSERT INTO media.delisted (content_id) SELECT content_id FROM media.known_images";
    sqlx::query(delist).execute(&pool).await.unwrap();
    assert_eq!(read_draft(setup, &path, first, &post).await, listed);
    assert_eq!(plays(setup, &path, second, second, &post).await.len(), 1);
    let forget = "DELETE FROM media.known_images";
    sqlx::query(forget).execute(&pool).await.unwrap();
    assert_eq!(read_draft(setup, &path, first, &post).await, listed);
}

/// The media module takes a longer video for a manifest that lasts, since a post
/// may show it. So the draft of a story has the limit of a story by itself.
#[sqlx::test(migrations = false)]
async fn a_video_in_the_draft_of_a_story_plays_for_a_minute_at_most(pool: PgPool) {
    let (mut setup, hosted, _dir) = start_hosted(&pool, None).await;
    takes_video_stories(&mut setup, &hosted);
    let (first, second) = (setup.device().await, setup.device().await);
    let path = agreed(&setup, &first, &second, &["story"]).await;
    let (files, shown, _) = filmed(&setup, &second).await;
    let files = files
        .each_ref()
        .map(|(bytes, kind)| (bytes.as_slice(), *kind));
    let at = setup.now();
    let manifest = register_files(&setup, &second, &files[..2], at, None).await;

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
}
