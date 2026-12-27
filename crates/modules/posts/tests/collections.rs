//! Collections: what a curator makes of one, and which posts none takes.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::AppState;
use ws_protocol::UnixTime;
use ws_protocol::post::Post;

const DAY: u64 = 86_400;

/// The path of the collection `number`.
fn path(number: u8) -> String {
    format!("/posts/staff/collections/{}", hex(&[number; 16]))
}

/// A collection of `posts`, as the curator read it at `version`.
fn body(version: u32, posts: &[String]) -> Value {
    json!({
        "version": version,
        "title": {"de": "Moos", "en": "Moss"},
        "sentence": {"de": "Was auf Steinen wächst.", "en": "What grows on stones."},
        "ends_at": START + 7 * DAY,
        "posts": posts,
    })
}

/// `body` with `value` at the JSON pointer `at`.
fn with(mut body: Value, at: &str, value: Value) -> Value {
    *body.pointer_mut(at).unwrap() = value;
    body
}

/// A post of the account `seed`.
async fn post_of(site: &Site, seed: u8) -> String {
    let author = site.creator(account(seed), seed).await;
    let envelope = author.post(&format!("Moss {seed}"));
    site.publish(&author, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    post_id(&envelope)
}

async fn posts_of(site: &Site, seeds: std::ops::RangeInclusive<u8>) -> Vec<String> {
    let mut posts = Vec::new();
    for seed in seeds {
        posts.push(post_of(site, seed).await);
    }
    posts
}

async fn put(site: &Site, number: u8, body: &Value) -> Reply {
    site.staff("PUT", &path(number), body).await
}

async fn kept(site: &Site) -> Value {
    let reply = site
        .staff("GET", "/posts/staff/collections", &Value::Null)
        .await;
    reply.assert_status(StatusCode::OK)["collections"].clone()
}

#[sqlx::test(migrations = false)]
async fn the_staff_log_says_each_thing_a_curator_changed(pool: PgPool) {
    let site = Site::start(pool).await;
    let posts = posts_of(&site, 1..=4).await;
    let [a, b, c, d] = <[String; 4]>::try_from(posts).unwrap();
    let whole = |action: &str| (action.to_owned(), hex(&[7; 16]));
    let part = |action: &str, post: &str| (action.to_owned(), hex(&[7; 16]) + post);

    let first = body(0, &[a.clone(), b.clone(), c.clone()]);
    let opened = put(&site, 7, &first).await;
    assert_eq!(opened.assert_status(StatusCode::OK), &json!({"version": 1}));
    let mut expected = vec![whole("collection_open")];
    expected.extend([&a, &b, &c].map(|post| part("collection_add", post)));
    assert_eq!(site.staff_log().await, expected);

    // An answer that got lost: the same again.
    assert_eq!(put(&site, 7, &first).await.body, json!({"version": 1}));
    assert_eq!(site.staff_log().await, []);

    let second = body(1, &[c.clone(), d.clone(), b.clone()]);
    let second = with(second, "/title/en", json!("Mosses"));
    assert_eq!(put(&site, 7, &second).await.body, json!({"version": 2}));
    let expected = [
        whole("collection_edit"),
        part("collection_take", &a),
        part("collection_add", &d),
        whole("collection_order"),
    ];
    assert_eq!(site.staff_log().await, expected);
    // Somebody who read the first one.
    put(&site, 7, &with(first, "/version", json!(1)))
        .await
        .assert_refused(StatusCode::CONFLICT, "collection_changed");

    let shown = |post: &String| json!({"post_id": post, "shown": true});
    let expected = json!([{
        "id": hex(&[7; 16]), "version": 2,
        "title": {"de": "Moos", "en": "Mosses"},
        "sentence": {"de": "Was auf Steinen wächst.", "en": "What grows on stones."},
        "started_at": START, "ends_at": START + 7 * DAY, "ended": false,
        "changed_by": hex(&CURATOR), "posts": [shown(&c), shown(&d), shown(&b)],
    }]);
    assert_eq!(kept(&site).await, expected);

    site.set_clock(START + DAY).await;
    for _ in 0..2 {
        let ended = site.staff("DELETE", &path(7), &Value::Null).await;
        ended.assert_status(StatusCode::NO_CONTENT);
    }
    assert_eq!(site.staff_log().await, [whole("collection_close")]);
    let after = kept(&site).await;
    assert_eq!(after[0]["ends_at"], START + DAY);
    assert_eq!(after[0]["ended"], true);
    put(&site, 7, &with(second, "/version", json!(3)))
        .await
        .assert_refused(StatusCode::CONFLICT, "collection_ended");
    let unknown = site.staff("DELETE", &path(8), &Value::Null).await;
    unknown.assert_refused(StatusCode::NOT_FOUND, "collection_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_collection_takes_what_everyone_reads_and_no_advertisement(pool: PgPool) {
    let site = Site::start(pool).await;
    let posts = posts_of(&site, 1..=3).await;
    let fern = site.creator(account(4), 4).await;
    let label = Post::new(
        fern.account,
        UnixTime::from_secs(START),
        None,
        vec![text_block("Ad")],
    )
    .unwrap()
    .with_paid_partnership(true);
    let labelled = fern.sign(&label);
    site.publish(&fern, &labelled)
        .await
        .assert_status(StatusCode::CREATED);
    let highlight = fern.post("At dawn");
    let row = json!({"post": b64(&highlight), "highlight": true}).to_string();
    let highlight = post_id(&highlight);
    site.put_raw(fern.account, &highlight, row.into_bytes())
        .await
        .assert_status(StatusCode::CREATED);
    let marked = post_of(&site, 5).await;
    let removed = post_of(&site, 6).await;
    for (sql, post) in [
        ("UPDATE posts.posts SET marked_as_ad = true", &marked),
        ("UPDATE posts.posts SET withheld_by = post_id", &removed),
    ] {
        let sql = format!(
            "{} WHERE encode(post_id, 'hex') = '{post}'",
            sql.replace("= post_id", "= substr(post_id, 1, 16)")
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&site.pool)
            .await
            .unwrap();
    }

    let candidate = async |post: &str| {
        let path = format!("/posts/staff/candidates/{post}");
        site.staff("GET", &path, &Value::Null).await
    };
    let fit = candidate(&posts[0]).await;
    assert_eq!(
        fit.assert_status(StatusCode::OK),
        &site.read(&posts[0]).await.body
    );
    let unread = (StatusCode::NOT_FOUND, "post_not_found");
    let unfit = (StatusCode::UNPROCESSABLE_ENTITY, "post_unfit");
    for (post, (status, code), why) in [
        (&post_id(&labelled), unfit, json!("advertising")),
        (&marked, unfit, json!("advertising")),
        (&highlight, unfit, json!("highlight")),
        (&removed, unread, Value::Null),
        (&post_id(b"none"), unread, Value::Null),
    ] {
        assert_eq!(candidate(post).await.body["unfit"], why);
        let wanted = body(0, &[posts[0].clone(), post.clone(), posts[1].clone()]);
        put(&site, 7, &wanted)
            .await
            .assert_refused_block(status, code, 1);
    }
    let again = fern.post("Two of one account");
    site.publish(&fern, &again).await;
    let first = fern.post("The first of them");
    site.publish(&fern, &first).await;
    let two = [post_id(&first), posts[0].clone(), post_id(&again)];
    put(&site, 7, &body(0, &two)).await.assert_refused_block(
        StatusCode::UNPROCESSABLE_ENTITY,
        "same_account",
        2,
    );
    assert_eq!(kept(&site).await, json!([]));
    assert_eq!(site.staff_log().await, []);

    // One that became unfit later keeps its place: nobody has to notice before
    // they change something else.
    put(&site, 7, &body(0, &posts))
        .await
        .assert_status(StatusCode::OK);
    sqlx::query("UPDATE posts.posts SET marked_as_ad = true")
        .execute(&site.pool)
        .await
        .unwrap();
    let edited = with(body(1, &posts), "/title/de", json!("Moose"));
    put(&site, 7, &edited).await.assert_status(StatusCode::OK);
    assert_eq!(kept(&site).await[0]["posts"][0]["shown"], false);

    // Its author deletes one that a moderator removed.
    sqlx::query("UPDATE posts.posts SET withheld_by = substr(post_id, 1, 16)")
        .execute(&site.pool)
        .await
        .unwrap();
    site.delete(account(1), &posts[0]).await;
    let left = kept(&site).await[0]["posts"].as_array().map(Vec::len);
    assert_eq!(left, Some(2));
}

#[sqlx::test(migrations = false)]
async fn a_collection_has_words_an_end_and_few_beside_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let posts = posts_of(&site, 1..=3).await;
    let good = body(0, &posts);
    let bad = StatusCode::BAD_REQUEST;
    let broken = StatusCode::UNPROCESSABLE_ENTITY;
    for (at, value, status, code) in [
        ("/posts", json!(posts[..2]), bad, "malformed"),
        (
            "/posts",
            json!([posts[0], posts[1], posts[0]]),
            bad,
            "malformed",
        ),
        ("/title", json!({"de": "Moos"}), bad, "malformed"),
        ("/title/de", json!("a".repeat(61)), broken, "invalid_words"),
        ("/title/en", json!(" "), broken, "invalid_words"),
        ("/sentence/de", json!("a\nb"), broken, "invalid_words"),
        (
            "/sentence/en",
            json!("a".repeat(201)),
            broken,
            "invalid_words",
        ),
        ("/ends_at", json!(START), broken, "invalid_end"),
        (
            "/ends_at",
            json!(START + 30 * DAY + 1),
            broken,
            "invalid_end",
        ),
        (
            "/version",
            json!(1),
            StatusCode::NOT_FOUND,
            "collection_not_found",
        ),
    ] {
        let reply = put(&site, 1, &with(good.clone(), at, value)).await;
        reply.assert_refused(status, code);
    }
    let longest = with(good.clone(), "/ends_at", json!(START + 30 * DAY));
    for number in 1..=6 {
        let reply = put(&site, number, &longest).await;
        reply.assert_status(StatusCode::OK);
    }
    put(&site, 7, &good)
        .await
        .assert_refused(StatusCode::CONFLICT, "too_many_collections");
    // The end counts from the start, however late somebody changes it.
    site.set_clock(START + DAY).await;
    let later = with(body(1, &posts), "/ends_at", json!(START + 31 * DAY));
    put(&site, 1, &later)
        .await
        .assert_refused(broken, "invalid_end");
    site.staff("DELETE", &path(1), &Value::Null).await;
    put(&site, 7, &good).await.assert_status(StatusCode::OK);
}

/// The ids of the running collections as everyone reads them.
async fn running(site: &Site) -> Vec<String> {
    let reply = site.call("GET", "/posts/collections", None).await;
    let list = reply.assert_status(StatusCode::OK)["collections"].clone();
    let ids = list.as_array().unwrap().iter().map(|one| one["id"].clone());
    ids.map(|id| id.as_str().unwrap().to_owned()).collect()
}

async fn open(site: &Site, number: u8) -> Reply {
    let path = format!("/posts/collections/{}", hex(&[number; 16]));
    site.call("GET", &path, None).await
}

#[sqlx::test(migrations = false)]
async fn readers_find_a_collection_until_it_ends_with_the_posts_they_may_read(pool: PgPool) {
    let site = Site::start(pool).await;
    let posts = posts_of(&site, 1..=4).await;
    let chosen = [&posts[2], &posts[0], &posts[3], &posts[1]].map(Clone::clone);
    put(&site, 7, &body(0, &chosen)).await;
    site.set_clock(START + DAY).await;
    put(&site, 8, &body(0, &posts[..3])).await;
    let [older, newer] = [7, 8].map(|number| hex(&[number; 16]));
    assert_eq!(running(&site).await, [newer.clone(), older.clone()]);

    let first = open(&site, 7).await;
    assert_eq!(
        first.assert_status(StatusCode::OK)["rule"],
        "chosen_by_staff"
    );
    assert_eq!(first.post_ids(), chosen);
    assert_eq!(first.body["title"]["en"], "Moss");
    let standings = first.body["directory"]["key_standings"].as_array();
    assert_eq!(standings.map(Vec::len), Some(4));

    let run = async |sql: &'static str, post: &str| {
        let query = sqlx::query(sql).bind(post);
        query.execute(&site.pool).await.unwrap();
    };
    let marked = "UPDATE posts.posts SET marked_as_ad = NOT marked_as_ad
                  WHERE encode(post_id, 'hex') = $1";
    let withheld = "UPDATE posts.posts SET withheld_by = CASE WHEN withheld_by IS NULL
                    THEN substr(post_id, 1, 16) END WHERE encode(post_id, 'hex') = $1";
    let missing = (StatusCode::NOT_FOUND, "collection_not_found");
    // Three are left of the first one, and two of the other.
    run(marked, &posts[0]).await;
    let left = [&posts[2], &posts[3], &posts[1]].map(Clone::clone);
    assert_eq!(open(&site, 7).await.post_ids(), left);
    open(&site, 8).await.assert_refused(missing.0, missing.1);
    assert_eq!(running(&site).await, [older]);
    run(withheld, &posts[1]).await;
    open(&site, 7).await.assert_refused(missing.0, missing.1);
    assert_eq!(running(&site).await, [""; 0]);
    // A moderator takes both back.
    run(marked, &posts[0]).await;
    run(withheld, &posts[1]).await;
    assert_eq!(open(&site, 7).await.post_ids(), chosen);

    site.set_clock(START + 7 * DAY).await;
    open(&site, 7).await.assert_refused(missing.0, missing.1);
    assert_eq!(running(&site).await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn the_hub_keeps_a_collection_for_184_days_after_its_end(pool: PgPool) {
    let site = Site::start(pool).await;
    let posts = posts_of(&site, 1..=3).await;
    put(&site, 7, &body(0, &posts)).await;
    let named = json!([{
        "title": {"de": "Moos", "en": "Moss"},
        "started_at": START,
        "ends_at": START + 7 * DAY,
    }]);
    let state = AppState::new(site.pool.clone()).with_key_directory(TestDirectory);
    for (secs, left) in [
        (7 * DAY + 184 * DAY - 1, true),
        (7 * DAY + 184 * DAY, false),
    ] {
        site.set_clock(START + secs).await;
        assert_eq!(ws_posts::drop_collections(&state).await, Ok(()));
        assert_eq!(
            kept(&site).await.as_array().map(Vec::len),
            Some(left.into())
        );
        let export = site.export(account(1)).await;
        let expected = if left { named.clone() } else { Value::Null };
        assert_eq!(export[0]["data"]["collections"], expected);
    }
}

/// Asks for `path` as the account `seed`, with `kept_out` in the body if given.
async fn as_author(site: &Site, seed: u8, path: &str, kept_out: Option<bool>) -> Reply {
    let (method, body) = kept_out.map_or(("GET", Body::empty()), |kept_out| {
        ("PUT", Body::from(json!({"kept_out": kept_out}).to_string()))
    });
    let path = format!("/posts/{path}");
    site.send(request(method, &path, Some(account(seed)), body))
        .await
}

#[sqlx::test(migrations = false)]
async fn an_author_is_told_and_keeps_a_post_or_all_of_theirs_out(pool: PgPool) {
    let site = Site::start(pool).await;
    let moss = site.creator(account(1), 1).await;
    let first = moss.post("Moss");
    site.publish(&moss, &first).await;
    let others = posts_of(&site, 2..=4).await;
    let posts = [&[post_id(&first)], &others[..]].concat();
    let told = "posts.post_collected";
    let same = body(0, &posts);
    // A repeat tells nobody again.
    for _ in 0..2 {
        put(&site, 7, &same).await.assert_status(StatusCode::OK);
        assert_eq!(site.events(told).await, 4);
    }
    let one = format!("{}/collections", posts[0]);
    let mine = "collections/mine";
    let refused = (StatusCode::NOT_FOUND, "post_not_found");
    for seed in [2, 9] {
        for body in [None, Some(true)] {
            let reply = as_author(&site, seed, &one, body).await;
            reply.assert_refused(refused.0, refused.1);
        }
    }

    for (version, path, exported) in [
        (1, one.as_str(), ("post", "not_in_collections")),
        (2, mine, ("not_in_collections", "all_posts")),
    ] {
        let in_it = as_author(&site, 1, mine, None).await.body;
        assert_eq!(in_it["collections"][0]["id"], hex(&[7; 16]));
        assert_eq!(in_it["collections"][0]["post_id"], posts[0]);
        assert_eq!(in_it["kept_out"], false);
        for _ in 0..2 {
            let left = as_author(&site, 1, path, Some(true)).await;
            left.assert_status(StatusCode::NO_CONTENT);
        }
        assert_eq!(as_author(&site, 1, path, None).await.body["kept_out"], true);
        assert_eq!(open(&site, 7).await.post_ids(), posts[1..]);
        let after = as_author(&site, 1, mine, None).await.body;
        assert_eq!(after["collections"], json!([]));
        let flags = async || -> Vec<Value> {
            let export = site.export(account(1)).await;
            let of_kind = export.into_iter().filter(|one| one["kind"] == exported.0);
            of_kind.map(|one| one["data"][exported.1].clone()).collect()
        };
        assert_eq!(flags().await, [json!(true)]);

        // The curator who does not know, and one who looks.
        let again = with(body(version, &posts), "/title/en", json!("Mosses"));
        put(&site, 7, &again).await.assert_refused_block(
            StatusCode::UNPROCESSABLE_ENTITY,
            "post_unfit",
            0,
        );
        let candidate = format!("/posts/staff/candidates/{}", posts[0]);
        let look = async || site.staff("GET", &candidate, &Value::Null).await.body;
        assert_eq!(look().await["unfit"], "kept_out");

        // Allowed again, it is back nowhere until a curator chooses it, of which
        // its author hears.
        let back = as_author(&site, 1, path, Some(false)).await;
        back.assert_status(StatusCode::NO_CONTENT);
        assert!(flags().await.iter().all(Value::is_null));
        assert_eq!(look().await["unfit"], Value::Null);
        assert_eq!(open(&site, 7).await.post_ids(), posts[1..]);
        let before = site.events(told).await;
        let reply = put(&site, 7, &again).await;
        reply.assert_status(StatusCode::OK);
        assert_eq!(site.events(told).await, before + 1);
    }

    // Later posts too, and nothing stays of a deleted post or account.
    as_author(&site, 1, mine, Some(true)).await;
    let later = moss.post("Later moss");
    site.publish(&moss, &later).await;
    let later = [&posts[1..], &[post_id(&later)]].concat();
    let reply = put(&site, 8, &body(0, &later)).await;
    reply.assert_refused_block(StatusCode::UNPROCESSABLE_ENTITY, "post_unfit", 3);
    as_author(&site, 1, &one, Some(true)).await;
    let gone = site.delete(account(1), &posts[0]).await;
    gone.assert_status(StatusCode::NO_CONTENT);
    let reply = as_author(&site, 1, &one, None).await;
    reply.assert_refused(refused.0, refused.1);
    TestStanding::delete(&site.pool, account(1)).await;
    site.run_outbox().await;
    let kept = "SELECT count(*) FROM posts.kept_out";
    let kept: i64 = sqlx::query_scalar(kept)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(kept, 0);
}
