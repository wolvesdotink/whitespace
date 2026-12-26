//! Text stories with the real identity and directory modules, on a hub
//! clock the tests set: a story is published, served with what a viewer
//! that holds only the hub root key needs to verify it, and stops being
//! served at its end, whether or not the worker has removed it. A reader
//! learns which accounts it follows have a live story, by the same rule, and
//! the likes of a story go with it.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now, request};
use common::hub::{certificates, settings, unb64};
use common::run_outbox;
use common::scan::scan;
use common::stories::{
    DAY, follow, id, ids, live, mentions, naming, put, put_with, signed, take_out, verified,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_identity::ManualClock;
use ws_protocol::post::{AspectRatio, ImageBlock, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{AccountId, ContentId, UnixTime};

async fn start(pool: PgPool) -> (Setup, Arc<ManualClock>) {
    // check-allow(test-clock): the hub's certificates start from a time the tests then set by hand.
    let start = now().as_secs() + 100_000;
    let clock = Arc::new(ManualClock::new(start));
    let setup = Setup::start_manual(pool, clock.clone(), settings(certificates(start)))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    (setup, clock)
}

fn text(device: &Device, created_at: u64, text: &str) -> Vec<u8> {
    let block = TextBlock::new(text).unwrap_or_else(|err| panic!("{err}"));
    signed(device, created_at, StoryContent::Text(block))
}

/// The `(account, newest_story_id)` pairs of `reader`'s row, in order.
async fn row(setup: &Setup, reader: &Device) -> Vec<(String, String)> {
    let reply = setup.call(reader, "GET", "/stories/following").await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.header("cache-control"), "no-store");
    let body = reply.json();
    let mut members: Vec<&str> = body
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys().map(String::as_str))
        .collect();
    members.sort_unstable();
    assert_eq!(members, ["accounts", "rule"]);
    assert_eq!(body["rule"], "newest_first");
    body["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            assert_eq!(entry.as_object().map(serde_json::Map::len), Some(3));
            assert_eq!(entry["kind"], "person");
            let text = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
            (text("account"), text("newest_story_id"))
        })
        .collect()
}

/// `reader`'s row, which must hold exactly the accounts of `followed`, the
/// accounts `reader` follows, whose read by account serves a story, each
/// with the first story that read serves.
async fn row_agrees(setup: &Setup, reader: &Device, followed: &[&Device]) -> Vec<(String, String)> {
    let row = row(setup, reader).await;
    let accounts: Vec<String> = followed
        .iter()
        .map(|device| hex(device.account.as_bytes()))
        .collect();
    for (device, account) in followed.iter().zip(&accounts) {
        let served = ids(&live(setup, device).await).into_iter().next();
        let shown = row.iter().find(|(a, _)| a == account).map(|(_, id)| id);
        assert_eq!(shown, served.as_ref(), "{account}");
    }
    assert!(row.iter().all(|(a, _)| accounts.contains(a)), "{row:?}");
    row
}

async fn remove_ended(setup: &Setup) -> u64 {
    ws_stories::remove_ended_now(&setup.state)
        .await
        .unwrap_or_else(|why| panic!("{why}"))
}

#[sqlx::test(migrations = false)]
async fn a_story_is_served_until_its_end_and_never_published_again(pool: PgPool) {
    let (setup, clock) = start(pool).await;
    let quill = setup.device().await;
    let first_at = setup.now().as_secs();
    let first = text(&quill, first_at, "Off to the lake.");
    let published = put(&setup, &quill, &first).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    clock.advance(10);
    let second = text(&quill, first_at + 10, "Back home.");
    assert_eq!(
        put(&setup, &quill, &second).await.status,
        StatusCode::CREATED
    );
    // A retry gets the first record.
    let retry = put(&setup, &quill, &first).await;
    assert_eq!(retry.status, StatusCode::OK, "{:?}", retry.body);
    assert_eq!(retry.json(), published.json());

    // Newest first, and nothing but the stories, their directory answers
    // and the rule: no count, nothing about readers.
    let page = live(&setup, &quill).await;
    assert_eq!(ids(&page), [id(&second), id(&first)]);
    let mut members: Vec<&str> = page
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys().map(String::as_str))
        .collect();
    members.sort_unstable();
    assert_eq!(members, ["directory", "rule", "stories"]);
    assert_eq!(page["rule"], "newest_first");
    let shown = verified(&setup, &quill, &page, 1).await;
    assert_eq!(shown.id().to_text(), id(&first));
    assert_eq!(shown.expires_at().as_secs(), first_at + DAY);

    // The hub serves the first story until its last second, and from its
    // end on neither the list nor a retry has it, before the worker ran.
    clock.set(first_at + DAY - 1);
    assert_eq!(ids(&live(&setup, &quill).await), [id(&second), id(&first)]);
    clock.set(first_at + DAY);
    assert_eq!(ids(&live(&setup, &quill).await), [id(&second)]);
    let ended = put(&setup, &quill, &first).await;
    assert_eq!(
        ended.assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );
    // The worker removes its row; the id is still never published again.
    assert_eq!(remove_ended(&setup).await, 1);
    let again = put(&setup, &quill, &first).await;
    assert_eq!(
        again.assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );
    assert_eq!(ids(&live(&setup, &quill).await), [id(&second)]);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_story_is_gone_and_its_id_refused_until_and_after_its_end(pool: PgPool) {
    let (setup, clock) = start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let at = setup.now().as_secs();
    let story = text(&quill, at, "Gone soon.");
    assert_eq!(
        put(&setup, &quill, &story).await.status,
        StatusCode::CREATED
    );
    let path = format!("/stories/{}", id(&story));

    // Another account's deletion reads as an unknown story.
    let theirs = setup.call(&moss, "DELETE", &path).await;
    assert_eq!(
        theirs.assert_problem(StatusCode::NOT_FOUND)["code"],
        "story_not_found"
    );
    for _ in 0..2 {
        let reply = setup.call(&quill, "DELETE", &path).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    }
    assert_eq!(ids(&live(&setup, &quill).await), Vec::<String>::new());
    let again = put(&setup, &quill, &story).await;
    assert_eq!(
        again.assert_problem(StatusCode::CONFLICT)["code"],
        "story_deleted"
    );

    // A story whose key is revoked in the second of its publication is
    // withheld; one published before the revocation stays.
    let kept = text(&moss, at, "Before the revocation.");
    assert_eq!(put(&setup, &moss, &kept).await.status, StatusCode::CREATED);
    clock.advance(1);
    let withheld = text(&moss, at + 1, "In the second of the revocation.");
    assert_eq!(
        put(&setup, &moss, &withheld).await.status,
        StatusCode::CREATED
    );
    setup.revoke(&moss).await;
    assert_eq!(ids(&live(&setup, &moss).await), [id(&kept)]);

    clock.set(at + DAY + 1);
    assert_eq!(remove_ended(&setup).await, 3);
    let after = put(&setup, &quill, &story).await;
    assert_eq!(
        after.assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );
}

#[sqlx::test(migrations = false)]
async fn the_hub_refuses_what_section_10_refuses(pool: PgPool) {
    let (setup, _clock) = start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let at = setup.now().as_secs();
    let block = |s: &str| StoryContent::Text(TextBlock::new(s).unwrap_or_else(|e| panic!("{e}")));
    let image = ImageBlock::new(ContentId::of(b"photo"), AspectRatio::Portrait9x16, "")
        .unwrap_or_else(|err| panic!("{err}"));
    let image = StoryContent::Image {
        manifest: ContentId::of(b"manifest"),
        image,
    };
    let other = Story::new(moss.account, UnixTime::from_secs(at), block("Not mine."))
        .and_then(|story| story.sign(&quill.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec();
    let cases: [(&str, &Device, Vec<u8>, StatusCode, &str); 8] = [
        (
            "an image story without a published manifest",
            &quill,
            signed(&quill, at, image),
            StatusCode::CONFLICT,
            "manifest_mismatch",
        ),
        (
            "created 300 s before the hub clock",
            &quill,
            text(&quill, at - 300, "Late."),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expired",
        ),
        (
            "created 299 s before the hub clock",
            &quill,
            text(&quill, at - 299, "Just in time."),
            StatusCode::CREATED,
            "",
        ),
        (
            "created 301 s after the hub clock",
            &quill,
            text(&quill, at + 301, "Early."),
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_yet_valid",
        ),
        (
            "a text not in NFC",
            &quill,
            text(&quill, at, "Cafe\u{301}"),
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_normalized",
        ),
        (
            "a text of 5001 clusters",
            &quill,
            text(&quill, at, &"a".repeat(5001)),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
        ),
        (
            "a story for another account",
            &quill,
            other.clone(),
            StatusCode::FORBIDDEN,
            "wrong_account",
        ),
        (
            "another account's key",
            &moss,
            other,
            StatusCode::FORBIDDEN,
            "wrong_signer",
        ),
    ];
    for (label, device, envelope, status, code) in cases {
        let reply = put(&setup, device, &envelope).await;
        assert_eq!(reply.status, status, "{label}: {:?}", reply.body);
        if !code.is_empty() {
            assert_eq!(reply.json()["code"], code, "{label}");
        }
    }

    // The path names another story than the body.
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(text(&quill, at, "A.")) }).to_string();
    let path = format!("/stories/{}", id(b"another"));
    let reply = setup.send(setup.signed(&quill, "PUT", &path, &body)).await;
    assert_eq!(
        reply.assert_problem(StatusCode::BAD_REQUEST)["code"],
        "story_id_mismatch"
    );
    let account = hex(quill.account.as_bytes());
    for path in [
        format!("/stories/by-account/{}", account.to_uppercase()),
        format!("/stories/by-account/{}", &account[2..]),
        format!("/stories/by-account/{account}?limit=1"),
    ] {
        let reply = setup.send(request("GET", &path, String::new(), None)).await;
        assert_eq!(
            reply.assert_problem(StatusCode::BAD_REQUEST)["code"],
            "malformed",
            "{path}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn the_row_holds_the_followed_accounts_with_a_live_story_by_the_newest(pool: PgPool) {
    let (setup, clock) = start(pool).await;
    let reader = setup.device().await;
    let quill = setup.device().await;
    let wren = setup.device().await;
    let moss = setup.device().await;
    let stranger = setup.device().await;
    let entry = |device: &Device, story: &str| (hex(device.account.as_bytes()), story.to_owned());
    let at = setup.now().as_secs();
    let story = async |device: &Device, after: u64, words: &str| {
        clock.set(at + after);
        let envelope = text(device, at + after, words);
        let reply = put(&setup, device, &envelope).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        id(&envelope)
    };
    let quill_first = story(&quill, 0, "Morning.").await;
    story(&wren, 10, "Noon.").await;
    let quill_newest = story(&quill, 20, "Evening.").await;
    let wren_newest = story(&wren, 20, "Also evening.").await;
    story(&stranger, 30, "Not followed.").await;
    story(&reader, 30, "My own.").await;
    assert_eq!(row_agrees(&setup, &reader, &[]).await, []);
    let all = [&quill, &wren, &moss];
    for device in all {
        follow(&setup, &reader, "PUT", device).await;
    }

    // Newest story first, and in one second the higher story id first.
    let mut evening = [entry(&quill, &quill_newest), entry(&wren, &wren_newest)];
    evening.sort_by(|a, b| b.1.cmp(&a.1));
    assert_eq!(row_agrees(&setup, &reader, &all).await, evening);

    // A deleted story leaves, and the account's older story takes its place.
    let path = format!("/stories/{quill_newest}");
    let deleted = setup.call(&quill, "DELETE", &path).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    let quill_now = entry(&quill, &quill_first);
    let wren_now = entry(&wren, &wren_newest);
    assert_eq!(
        row_agrees(&setup, &reader, &all).await,
        [wren_now.clone(), quill_now.clone()]
    );

    // A newest story withheld by a revocation in its second leaves the
    // account with its older story, as the read by account does.
    let kept = story(&moss, 40, "Before the revocation.").await;
    story(&moss, 41, "In the second of the revocation.").await;
    setup.revoke(&moss).await;
    let moss_now = entry(&moss, &kept);
    assert_eq!(
        row_agrees(&setup, &reader, &all).await,
        [moss_now.clone(), wren_now.clone(), quill_now.clone()]
    );

    // A story ends for the row in the second it ends for the read.
    clock.set(at + DAY - 1);
    assert_eq!(
        row_agrees(&setup, &reader, &all).await,
        [moss_now.clone(), wren_now.clone(), quill_now]
    );
    clock.set(at + DAY);
    assert_eq!(
        row_agrees(&setup, &reader, &all).await,
        [moss_now.clone(), wren_now]
    );

    // An unfollowed account leaves.
    follow(&setup, &reader, "DELETE", &wren).await;
    assert_eq!(
        row_agrees(&setup, &reader, &[&quill, &moss]).await,
        [moss_now]
    );

    // The refusals of the feed's route for the same causes.
    let path = "/stories/following";
    let unsigned = setup.send(request("GET", path, String::new(), None)).await;
    assert_eq!(
        unsigned.status,
        StatusCode::UNAUTHORIZED,
        "{:?}",
        unsigned.body
    );
    for (label, target, body) in [
        ("a query", "/stories/following?limit=1", ""),
        ("a body", path, "{}"),
    ] {
        let reply = setup.send(setup.signed(&reader, "GET", target, body)).await;
        assert_eq!(
            reply.assert_problem(StatusCode::BAD_REQUEST)["code"],
            "malformed",
            "{label}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn the_row_holds_at_most_its_cap_of_accounts(pool: PgPool) {
    let (setup, clock) = start(pool.clone()).await;
    let reader = setup.device().await;
    let at = setup.now().as_secs();
    let cap = ws_stories::MAX_FOLLOWED_WITH_STORIES;
    // The newest author publishes and is followed through the API.
    let author = setup.device().await;
    clock.set(at + cap as u64);
    let envelope = text(&author, at + cap as u64, "Hello.");
    let published = put(&setup, &author, &envelope).await;
    assert_eq!(published.status, StatusCode::CREATED);
    follow(&setup, &reader, "PUT", &author).await;
    // `cap` older authors are written as rows, each with a copy of that story:
    // the row reads only its columns. Author n publishes n seconds after `at`.
    let crowd = format!(
        r"CREATE TABLE crowd AS SELECT n, substr(sha256(n::text::bytea), 1, 16) AS account,
              sha256(n::text::bytea) AS key, '\x01'::bytea || sha256(n::text::bytea) AS story_id
          FROM generate_series(0, {}) n",
        cap - 1
    );
    let stories = format!(
        "INSERT INTO stories.stories
             (story_id, account, published_at, envelope, signer_key_id, record)
         SELECT c.story_id, c.account, {at} + c.n, s.envelope, c.key, s.record
         FROM crowd c, stories.stories s"
    );
    for sql in [
        "ALTER TABLE identity.accounts DROP CONSTRAINT accounts_creation_key_id_fkey",
        &crowd,
        "INSERT INTO identity.account_ids SELECT account, 0 FROM crowd",
        "INSERT INTO identity.accounts (account, root_key, recorded_at, creation_key_id)
         SELECT account, account, 0, key FROM crowd",
        "INSERT INTO identity.device_keys (key_id, account, device_key, certificate, recorded_at)
         SELECT key, account, '', '', 0 FROM crowd",
        &stories,
        "INSERT INTO social.accounts (account, follower_count, follower_issued)
         SELECT account, 1, 1 FROM crowd",
        // After the one follow that is there, which holds position 1.
        "INSERT INTO social.follows (follower, followee, following_position, follower_position)
         SELECT one.follower, crowd.account, crowd.n + 2, 1 FROM crowd, social.follows AS one",
    ] {
        let done = sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&pool).await;
        done.unwrap_or_else(|err| panic!("{err}: {sql}"));
    }
    let older: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT account, story_id FROM crowd ORDER BY n DESC")
            .fetch_all(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let mut newest = vec![(hex(author.account.as_bytes()), id(&envelope))];
    newest.extend(older.iter().map(|(account, story)| {
        let story = ContentId::from_bytes(story).unwrap_or_else(|err| panic!("{err}"));
        (hex(account), story.to_text())
    }));
    assert_eq!(row(&setup, &reader).await, newest[..cap]);
    // The newest account's story is withheld: the account the cap left
    // out takes its place.
    setup.revoke(&author).await;
    assert_eq!(row(&setup, &reader).await, newest[1..]);
}

#[sqlx::test(migrations = false)]
async fn the_likes_of_a_story_last_until_it_ends_or_is_deleted(pool: PgPool) {
    let (setup, clock) = start(pool.clone()).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let at = setup.now().as_secs();
    let [deleted, ended] = ["Gone soon.", "Until tomorrow."].map(|words| text(&quill, at, words));
    let like = |story: &[u8]| format!("/social/story-likes/{}", id(story));
    for story in [&deleted, &ended] {
        let reply = put(&setup, &quill, story).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let reply = setup.call(&moss, "PUT", &like(story)).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    }
    let path = format!("/stories/{}", id(&deleted));
    let reply = setup.call(&quill, "DELETE", &path).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);

    // What moss likes, and how many like the second story, by the clock alone.
    let likers = format!("{}/likers", like(&ended));
    clock.set(at + DAY - 1);
    let mine = setup.call(&moss, "GET", "/social/story-likes").await;
    assert_eq!(mine.json()["story_ids"], json!([id(&ended)]));
    let total = setup.call(&quill, "GET", &likers).await;
    assert_eq!(total.json()["total"], 1, "{:?}", total.body);
    clock.set(at + DAY);
    let mine = setup.call(&moss, "GET", "/social/story-likes").await;
    assert_eq!(mine.json()["story_ids"], json!([]));
    for (by, method, path) in [
        (&quill, "GET", &likers),
        (&moss, "PUT", &like(&ended)),
        (&moss, "PUT", &like(&deleted)),
    ] {
        let refused = setup.call(by, method, path).await;
        let problem = refused.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem["code"], "story_not_found");
    }

    // The rows go with the events of the deletion and of the worker's round.
    let rows = async || -> Vec<String> {
        common::run_outbox(&pool).await;
        let left = "SELECT encode(post_id, 'hex') FROM social.liked_posts";
        let left = sqlx::query_scalar(left).fetch_all(&pool).await;
        left.unwrap_or_else(|err| panic!("{err}"))
    };
    assert_eq!(rows().await, [id(&ended)]);
    assert_eq!(remove_ended(&setup).await, 2);
    assert_eq!(rows().await, Vec::<String>::new());
}

/// The opening and the account lie nowhere in the hub afterwards that they did
/// not lie before the story, so no copy of the request holds them either.
#[sqlx::test(migrations = false)]
async fn who_takes_their_name_out_of_a_story_leaves_no_trace_of_it(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (story, opening) = naming(&quill, setup.now().as_secs(), moss.account);
    let needles = BTreeMap::from([
        ("account".to_owned(), hex(moss.account.as_bytes())),
        ("key".to_owned(), hex(&unb64(&json!(opening))[16..])),
    ]);
    // Answers alike for a story that is not there.
    take_out(&setup, &moss, &story).await;
    run_outbox(&pool).await;
    let mut before = scan(&pool, &needles).await;
    // That somebody asked for a block with them once, as a like or a follow
    // does, and that they once got a notification, whatever it was of.
    for column in ["social.accounts.account", "notifications.last_ids.account"] {
        let holds = BTreeSet::from(["account".to_owned()]);
        before.insert(column.to_owned(), holds);
    }

    let sent = json!({ "mention": opening });
    let published = put_with(&setup, &quill, &story, sent.clone()).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    // Nobody else takes it out, the author included.
    take_out(&setup, &quill, &story).await;
    let page = live(&setup, &quill).await;
    assert_eq!(mentions(&page), [json!(opening)]);
    let shown = verified(&setup, &quill, &page, 0).await;
    assert_eq!(
        shown.story().mentioned(&unb64(&json!(opening))),
        Some(moss.account)
    );

    run_outbox(&pool).await;
    take_out(&setup, &moss, &story).await;
    let retry = put_with(&setup, &quill, &story, sent).await;
    assert_eq!(retry.status, StatusCode::OK, "{:?}", retry.body);
    let page = live(&setup, &quill).await;
    assert_eq!(mentions(&page), [Value::Null]);
    let still = verified(&setup, &quill, &page, 0).await;
    assert_eq!(still.id().to_text(), id(&story));
    run_outbox(&pool).await;
    assert_eq!(scan(&pool, &needles).await, before);
}

#[sqlx::test(migrations = false)]
async fn a_story_mentions_another_person_without_a_block_between_them(pool: PgPool) {
    let (setup, _clock) = start(pool.clone()).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (blocks, blocked) = (setup.device().await, setup.device().await);
    let block = async |by: &Device, whom: &Device| {
        let path = format!("/social/blocks/{}", hex(whom.account.as_bytes()));
        let reply = setup.call(by, "PUT", &path).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    };
    block(&blocks, &quill).await;
    block(&quill, &blocked).await;
    let at = setup.now().as_secs();
    let (of_moss, opening) = naming(&quill, at, moss.account);
    let (_, another) = naming(&quill, at, moss.account);
    let silent = text(&quill, at, "At the lake.");
    for (label, story, sent) in [
        ("a mention without its opening", &of_moss, json!({})),
        (
            "an opening without a mention",
            &silent,
            json!({"mention": opening}),
        ),
        ("another opening", &of_moss, json!({"mention": another})),
        (
            "half an opening",
            &of_moss,
            json!({"mention": opening[..32]}),
        ),
    ] {
        let reply = put_with(&setup, &quill, story, sent).await;
        let problem = reply.assert_problem(StatusCode::BAD_REQUEST);
        assert_eq!(problem["code"], "malformed", "{label}");
    }
    for (label, account) in [
        ("themselves", quill.account),
        ("nobody", AccountId::from_bytes([7; 16])),
        ("who blocks them", blocks.account),
        ("whom they block", blocked.account),
    ] {
        let (story, opening) = naming(&quill, at, account);
        let reply = put_with(&setup, &quill, &story, json!({"mention": opening})).await;
        let problem = reply.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "mention_refused", "{label}");
    }

    // A block that begins later ends the mentions both ways.
    for (author, mentioned) in [(&quill, &moss), (&moss, &quill)] {
        let (story, opening) = naming(author, at, mentioned.account);
        let reply = put_with(&setup, author, &story, json!({"mention": opening})).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        assert_eq!(mentions(&live(&setup, author).await), [json!(opening)]);
    }
    block(&moss, &quill).await;
    run_outbox(&pool).await;
    for author in [&quill, &moss] {
        assert_eq!(mentions(&live(&setup, author).await), [Value::Null]);
    }
}
