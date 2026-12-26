//! Two people who agree on terms, over the hub with every module: the
//! signatures verify against the device keys the identity module holds, and
//! the second one makes a project in the projects module. And what each of the
//! two learns of the other in their notifications.

use crate::common;

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::images::png;
use common::notifications::{self, a_minute_later};
use common::relay::{self, PhotoNode, move_photos, relay_from};
use common::storage::{grant, photo_post, start_hosted, upload_and_register};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post};
use ws_protocol::terms::{Side, Terms, TermsSignature};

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
/// that have `parts` parts, posts of `second`. Returns the path of the request.
async fn agreed(setup: &Setup, first: &Device, second: &Device, parts: usize) -> String {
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
    let part = json!({ "kind": "post", "by": "second", "shows": "The harbour.",
        "last_day": setup.now().as_secs() / 86_400 + 1 });
    let words = json!({
        "number": 1, "owner": "second", "answer_days": 7, "change_rounds": 2,
        "public_days": 90, "shares_figures": false, "title": "Harbour", "agreed": "",
        "parts": vec![part; parts], "note": "",
    });
    let written = told(setup, first, &format!("{path}/terms"), &words).await;
    let signed = sign(setup, first, Side::First, &path, &written).await;
    sign(setup, second, Side::Second, &path, &signed).await;
    path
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
    let setting = "/collaborations/requests-from";
    let everyone = json!({"requests_from": "everyone"}).to_string();
    let set = setup.send(setup.signed(&second, "PUT", setting, &everyone));
    assert_eq!(set.await.status, StatusCode::NO_CONTENT);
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
    let path = agreed(&setup, &first, &second, 2).await;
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
