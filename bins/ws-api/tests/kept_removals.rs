//! What a removal as terrorist content keeps, for whom and for how long, with
//! the real modules and hosted storage.

use crate::common;

use axum::http::StatusCode;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::now;
use common::reports::{Site, id, terrorist, text};
use common::storage::{TempDir, photo_post};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::operator::{Order, export_kept, extend_kept};
use ws_core::{day_of, format_day, parse_hex};
use ws_protocol::post::TextBlock;
use ws_protocol::story::StoryContent;
use ws_protocol::{ContentId, UnixTime};

const DAY: u64 = 86_400;
const NOTHING: &str = "the case keeps nothing";

fn order(site: &Site) -> Order {
    Order::parse(&site.moderator_id, "A court asks for it.").unwrap_or_else(|err| panic!("{err}"))
}

/// What the operator hands out of `case`, with the bytes of its media.
pub(crate) async fn handed_out(
    site: &Site,
    storage: Option<&TempDir>,
    case: &str,
) -> Result<(Value, Vec<Vec<u8>>), String> {
    let out = TempDir::new();
    let to = out.0.join("kept");
    let (pool, storage) = (site.setup.state.pool(), storage.map(|dir| dir.0.as_path()));
    export_kept(pool, storage, case, &order(site), &to).await?;
    let read = |name: &str| std::fs::read(to.join(name)).map_err(|err| err.to_string());
    let removal: Value = serde_json::from_slice(&read("removal.json")?).unwrap_or_default();
    let media = removal["media"].as_array().into_iter().flatten();
    let held = media.filter(|object| object["held"] == true);
    let files = held.map(|object| read(&text(&object["content_id"])));
    let files = files.collect::<Result<_, _>>()?;
    Ok((removal, files))
}

/// Lets 184 days pass for what is kept, then the worker's hourly task runs.
async fn after_184_days(site: &Site) {
    sqlx::query("UPDATE moderation.preserved SET until = until - 184 * 86400")
        .execute(site.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let cleared = ws_moderation::clear_contacts_now(&site.setup.state).await;
    assert_eq!(cleared, Ok(0));
}

async fn renew(site: &Site) {
    let renewal = ws_media::renew_leases(&site.setup.state).await;
    assert!(renewal.is_ok_and(|report| report.failed == 0));
}

/// Waits until the provider's sweep left `files` files in `dir`.
async fn left(dir: &TempDir, files: usize) {
    let stored = || std::fs::read_dir(dir.0.join("objects")).map_or(0, Iterator::count);
    let swept = async {
        while stored() != files {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let limit = std::time::Duration::from_secs(30);
    let swept = tokio::time::timeout(limit, swept).await;
    assert!(swept.is_ok(), "{} files, not {files}", stored());
}

async fn case_of_post(site: &Site, post: &str) -> String {
    let content = json!({"kind": "post", "post_id": post, "author": id(&site.owner)});
    site.case_of(json!({ "post_id": post }), content).await
}

/// [`terrorist`] without the mark, so that nothing is kept.
fn unmarked() -> Value {
    let mut removal = terrorist();
    removal["terrorist"] = json!(false);
    removal
}

#[sqlx::test(migrations = false)]
async fn a_photo_outlives_its_account_for_184_days_and_is_served_to_nobody(pool: PgPool) {
    let (site, _hosted, dir) = Site::start_hosted(&pool).await;
    // PNGs of 64 by 64 pixels.
    let photos = [1, 2, 3].map(|seed| common::images::png(83 + 64 * 193 + 5, seed));
    let mut cases = Vec::new();
    for photo in &photos {
        let post = photo_post(&site.setup, &site.owner, photo).await;
        cases.push(case_of_post(&site, &post).await);
    }
    // Somebody else's post has the photo too, and its lease is renewed.
    photo_post(&site.setup, &site.reporter, &photos[0]).await;
    let ways = [(true, true), (false, true), (true, false)];
    for (case, (terrorist, delist)) in cases.iter().zip(ways) {
        let mut decision = common::reports::terrorist();
        decision["terrorist"] = terrorist.into();
        decision["delist_media"] = delist.into();
        assert_eq!(site.decide(case, decision).await["terrorist"], terrorist);
    }
    site.run_outbox().await;

    // The person reads it, in the statements and in the export.
    let statements = site.own(&site.owner, "/moderation/statements").await;
    let mut all = statements["statements"].as_array().into_iter().flatten();
    let kept = all.find(|statement| statement["case_id"] == json!(cases[0]));
    let kept = kept.unwrap_or_else(|| panic!("{statements}"));
    let until = kept["decided_at"].as_i64().map(|at| at + 184 * 86_400);
    assert_eq!(
        (&kept["terrorist"], &kept["kept_until"]),
        (&json!(true), &json!(until))
    );
    let export = site.export(&site.owner).await;
    let told = |case: &String| {
        let mut lines = export.lines().filter(|line| line.contains("kept_removal"));
        let line = lines.find(|line| line.contains(case)).unwrap_or("null");
        serde_json::from_str::<Value>(line).unwrap()["data"].clone()
    };
    let expected = json!({"case_id": cases[0], "kind": "post", "kept_until": until});
    assert_eq!((told(&cases[0]), told(&cases[1])), (expected, Value::Null));

    site.delete_account(&site.owner).await;
    site.run_outbox().await;
    renew(&site).await;
    // The sweep takes the photo that is not kept.
    left(&dir, 2).await;
    let object = ContentId::of(&photos[0]).to_text();
    let read = common::get(&format!("/hosted-storage/v1/objects/{object}"));
    assert_eq!(site.setup.send(read).await.status, StatusCode::NOT_FOUND);
    let path = format!("/moderation/cases/{}/images/{object}", cases[0]);
    let read = site.try_staff("GET", &path, None).await;
    assert_eq!(read.0, StatusCode::NOT_FOUND);
    let (removal, files) = handed_out(&site, Some(&dir), &cases[0]).await.unwrap();
    assert_eq!(files, [photos[0].clone()]);
    let author = json!(id(&site.owner));
    assert_eq!(
        (&removal["content"]["words"], &removal["author"]),
        (&json!(["A photo."]), &author)
    );
    for record in ["envelope", "record", "manifest"] {
        assert!(
            !text(&removal["content"][record]).is_empty(),
            "{record}: {removal}"
        );
    }
    let log = site.staff("GET", "/staff/log", None).await;
    assert_eq!(
        (&log["entries"][0]["action"], &log["entries"][0]["resource"]),
        (&json!("kept_export"), &json!(cases[0]))
    );
    let other = handed_out(&site, Some(&dir), &cases[2]).await.unwrap();
    assert_eq!(other.1, [photos[2].clone()]);
    let nothing = handed_out(&site, Some(&dir), &cases[1]).await;
    assert_eq!(nothing, Err(NOTHING.to_owned()));

    // Nothing is handed out for somebody who is no owner, or without the media.
    let stranger = Order::parse(&"0".repeat(site.moderator_id.len()), "A court.").unwrap();
    let to = dir.0.join("kept");
    let pool = site.setup.state.pool();
    for (storage, order) in [(Some(&*dir.0), &stranger), (None, &order(&site))] {
        let refused = export_kept(pool, storage, &cases[0], order, &to).await;
        assert!(refused.is_err() && !to.exists(), "{refused:?}");
    }
    // A damaged file and a missing one are named beside the words.
    let stored = std::fs::read_dir(dir.0.join("objects")).unwrap();
    let stored = stored.map(|file| file.unwrap().path());
    for path in stored.collect::<Vec<_>>() {
        if std::fs::read(&path).unwrap() == photos[0] {
            std::fs::write(&path, b"damaged").unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
    }
    for (case, why) in [(&cases[0], "damaged"), (&cases[2], "not readable")] {
        let to = dir.0.join(case);
        let failed = export_kept(pool, Some(&dir.0), case, &order(&site), &to).await;
        assert!(failed.is_err_and(|err| err.starts_with("1 files of the media")));
        let removal = std::fs::read(to.join("removal.json")).unwrap();
        let removal: Value = serde_json::from_slice(&removal).unwrap();
        assert_eq!(removal["content"]["words"], json!(["A photo."]));
        let media = &removal["media"][0];
        assert_eq!(media["held"], false);
        assert!(text(&media["error"]).contains(why), "{media}");
    }

    // The end comes while a pass tells the provider of the kept photo, as after
    // an outage. The provider hears of it again. No other is untold, or the
    // pass could wait there and miss the race.
    let untold = "UPDATE media.delisted SET provider_told = false
                  WHERE content_id IN (SELECT content_id FROM media.preserved)";
    sqlx::query(untold).execute(pool).await.unwrap();
    let mut first = pool.begin().await.unwrap();
    sqlx::query("SELECT FROM media.delisted FOR UPDATE")
        .execute(&mut *first)
        .await
        .unwrap();
    let pass = async {
        common::lock_waiters(pool, 1).await;
        renew(&site).await;
    };
    let commit = async {
        common::lock_waiters(pool, 2).await;
        first.commit().await.unwrap();
    };
    tokio::join!(after_184_days(&site), pass, commit);
    renew(&site).await;
    left(&dir, 0).await;
    let gone = handed_out(&site, Some(&dir), &cases[0]).await;
    assert_eq!(gone, Err(NOTHING.to_owned()));
}

#[sqlx::test(migrations = false)]
async fn an_order_starts_the_keeping_of_a_removal_and_its_reversal_ends_it(pool: PgPool) {
    let (site, _hosted, dir) = Site::start_hosted(&pool).await;
    let photo = common::images::png(83 + 64 * 193 + 5, 1);
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let case = case_of_post(&site, &post).await;
    site.decide(&case, unmarked()).await;
    assert!(!site.keeps(&case).await);
    for reference in ["AO-1", "AO-2"] {
        let entered = site.enter(reference, json!({"post_id": post})).await;
        assert_eq!(entered["content"][0]["case_id"], json!(case));
    }
    let path = format!("/posts/{post}");
    let deletion = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    site.run_outbox().await;
    let kept = handed_out(&site, Some(&dir), &case).await.unwrap();
    assert_eq!(kept.1, [photo]);

    let of = json!({"case_id": case});
    site.reverse(&site.owner, of, None).await;
    site.run_outbox().await;
    assert_eq!(ws_posts::release_kept(&site.setup.state).await, Ok(()));
    site.run_outbox().await;
    renew(&site).await;
    left(&dir, 0).await;
    let gone = handed_out(&site, Some(&dir), &case).await;
    assert_eq!(gone, Err(NOTHING.to_owned()));
    let read = site.setup.send(common::get(&path)).await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn two_orders_at_once_keep_one_copy_and_a_reversal_at_once_leaves_none(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let post = publish(&site.setup, &site.owner, "A post.").await;
    let mut removed = Vec::new();
    for words in ["One.", "Two."] {
        let envelope = comment(&site.owner, &post, words);
        send(&site.setup, &site.owner, &envelope).await;
        assert_eq!(review(&site.setup).await.decided, 1);
        let named = json!({"post_id": post, "comment_id": comment_id(&envelope)});
        let reply = site.report_of(&site.reporter, named.clone()).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let queue = site.staff("GET", "/moderation/cases", None).await;
        let case = text(&queue["cases"][0]["case_id"]);
        site.decide(&case, unmarked()).await;
        removed.push((named, case));
    }
    // Whoever starts the keeping waits here, with the row of its case.
    let block = async || {
        let mut first = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE moderation.preserved IN SHARE MODE")
            .execute(&mut *first)
            .await
            .unwrap();
        first
    };
    let commit = async |first: sqlx::Transaction<'static, sqlx::Postgres>| {
        common::lock_waiters(&pool, 2).await;
        first.commit().await.unwrap();
    };

    let (named, case) = &removed[0];
    let first = block().await;
    tokio::join!(
        site.enter("AO-1", named.clone()),
        site.enter("AO-2", named.clone()),
        commit(first)
    );
    assert!(site.keeps(case).await);

    let (named, case) = &removed[1];
    let path = site.contest(&site.owner, json!({"case_id": case})).await;
    let first = block().await;
    let reversal = async {
        common::lock_waiters(&pool, 1).await;
        let reversed = common::reports::reversed(None);
        site.staff("POST", &path, Some(reversed)).await
    };
    tokio::join!(site.enter("AO-3", named.clone()), reversal, commit(first));
    assert!(!site.keeps(case).await);
}

#[sqlx::test(migrations = false)]
async fn a_forged_order_keeps_nothing_once_somebody_else_says_so(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let profile = json!({"handle": "moss", "display_name": "Moss", "bio": "Join us."});
    let made = site
        .send(&site.owner, "PUT", "/profiles/me", &profile)
        .await;
    assert!(made.status.is_success(), "{:?}", made.body);
    let named = json!({"account": id(&site.owner)});
    let reply = site.report_of(&site.reporter, named.clone()).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let queue = site.staff("GET", "/moderation/cases", None).await;
    let case = text(&queue["cases"][0]["case_id"]);
    let mut handle = unmarked();
    handle["fields"] = json!(["handle"]);
    site.decide(&case, handle).await;

    let mut paths = Vec::new();
    for reference in ["AO-1", "AO-2"] {
        let entered = site.enter(reference, named.clone()).await;
        let piece = &entered["content"][0];
        assert_eq!(
            (&piece["case_id"], &piece["withheld_fields"]),
            (&json!(case), &json!(["handle"]))
        );
        let id = text(&entered["order_id"]);
        paths.push(format!("/moderation/orders/{id}/answer"));
    }
    let forged = json!({"not_an_order": true});
    let (status, own) = site
        .try_staff("POST", &paths[0], Some(forged.clone()))
        .await;
    assert_eq!(
        (status, &own["pointer"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("/not_an_order"))
    );
    sqlx::query("UPDATE moderation.orders SET staff = substr(sha256('another'), 1, 16)")
        .execute(&pool)
        .await
        .unwrap();
    // The other order may be real, and the first can turn out to be forged
    // after its answer.
    site.staff("POST", &paths[0], Some(json!({"not_an_order": false})))
        .await;
    for (path, kept) in paths.iter().zip([true, false]) {
        let said = site.staff("POST", path, Some(forged.clone())).await;
        assert_eq!(said["not_an_order"], true);
        assert_eq!(site.keeps(&case).await, kept);
    }
}

/// The hub tells of a silent removal between the entry of the order that starts
/// the keeping and the word that it was forged.
#[sqlx::test(migrations = false)]
async fn a_forged_order_keeps_nothing_of_a_removal_that_was_silent(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let post = publish(&site.setup, &site.owner, "Moss.").await;
    let named = json!({"post_id": post});
    let order = json!({"kind": "content", "authority": "Office of the Interior", "country": "DE",
        "cross_border": false, "reference": "AO-1", "legal_basis": "Section 95a",
        "received_at": site.setup.now().as_secs(), "category": "hate", "territory": "Germany",
        "redress": "An action within a month"});
    let entered = json!({"order": order, "content": [named],
        "silent_until": site.setup.now().as_secs() + 86_400});
    site.staff("POST", "/moderation/orders", Some(entered))
        .await;
    let queue = site.staff("GET", "/moderation/cases", None).await;
    let case = text(&queue["cases"][0]["case_id"]);
    let removal = json!({"outcome": "removed", "ground": "illegal", "law": "Section 95a",
        "explanation": "It calls for violence."});
    site.decide(&case, removal).await;
    let set = async |sql: &'static str| {
        let set = sqlx::query(sql).execute(&pool).await;
        set.unwrap_or_else(|err| panic!("{err}"));
    };
    set("UPDATE moderation.decisions SET decided_at = decided_at - 60").await;
    let forged = site.enter("AO-2", named).await;
    assert!(site.keeps(&case).await);

    set("UPDATE moderation.orders SET silent_until = 1 WHERE silent_until IS NOT NULL").await;
    let round = ws_moderation::clear_contacts_now(&site.setup.state).await;
    round.unwrap_or_else(|err| panic!("{err}"));
    set("UPDATE moderation.orders SET staff = substr(sha256('another'), 1, 16)").await;
    let path = format!("/moderation/orders/{}/answer", text(&forged["order_id"]));
    site.staff("POST", &path, Some(json!({"not_an_order": true})))
        .await;
    assert!(!site.keeps(&case).await);
}

#[sqlx::test(migrations = false)]
async fn every_kind_of_content_is_kept_and_longer_when_a_court_asks(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (owner, author) = (&site.owner, id(&site.owner));
    let made = async |method: &str, path: &str, body: Value| {
        let reply = site.send(owner, method, path, &body).await;
        assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
        text(&reply.json()["id"])
    };
    let mut profile = json!({"handle": "moss", "display_name": "Moss", "bio": "Join us."});
    profile["links"] = json!(["https://example.org/join"]);
    profile["title"] = json!("Mover");
    profile["legal_notice"] = json!("Moss, 1 Fern Lane");
    made("PUT", "/profiles/me", profile).await;
    sqlx::query("UPDATE profiles.profiles SET goal = 'A van.', goal_public = true")
        .execute(&pool)
        .await
        .unwrap();
    let post = publish(&site.setup, owner, "A post.").await;
    let envelope = comment(owner, &post, "A comment.");
    send(&site.setup, owner, &envelope).await;
    assert_eq!(review(&site.setup).await.decided, 1);
    let comment = comment_id(&envelope);
    let block = TextBlock::new("A story.").unwrap();
    let story = common::stories::signed(owner, now().as_secs(), StoryContent::Text(block));
    common::stories::put(&site.setup, owner, &story).await;
    let story = common::stories::id(&story);
    let page =
        |key: &str| json!({"name": "Moss", "description": "", "creation_key": key.repeat(16)});
    let organisation = made("POST", "/organisations", page("01")).await;
    let website = format!("/organisations/{organisation}/website");
    made("PUT", &website, json!({"website": "https://example.org"})).await;
    sqlx::query("INSERT INTO organisations.verified_websites VALUES ($1, $2)")
        .bind("https://example.org")
        .bind(parse_hex::<16>(organisation.as_bytes()))
        .execute(&pool)
        .await
        .unwrap();
    let project = made("POST", "/projects", page("02")).await;
    sqlx::query("UPDATE projects.projects SET public_at = now()")
        .execute(&pool)
        .await
        .unwrap();

    for named in [
        json!({"post_id": post, "comment_id": comment}),
        json!({"post_id": post}),
        json!({"story_id": story}),
        json!({"account": author}),
        json!({"organisation_id": organisation}),
        json!({"project_id": project}),
    ] {
        let reply = site.report_of(&site.reporter, named).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    }
    let queue = site.staff("GET", "/moderation/cases", None).await["cases"].clone();
    let queue = queue.as_array().into_iter().flatten();
    let cases = queue.map(|case| (text(&case["content"]["kind"]), text(&case["case_id"])));
    let cases: Vec<_> = cases.collect();
    assert_eq!(cases.len(), 6);
    // The story ends before the decision.
    sqlx::query("UPDATE stories.stories SET published_at = published_at - 86400")
        .execute(&pool)
        .await
        .unwrap();
    for (kind, case) in &cases {
        let mut decision = terrorist();
        if kind == "profile" {
            decision["fields"] = json!(["bio"]);
        }
        site.decide(case, decision).await;
    }

    let day = |days: u64| format_day(day_of(UnixTime::from_secs(now().as_secs() + days * DAY)));
    let of_story = cases.iter().find(|(kind, _)| kind == "story");
    let first = &of_story.unwrap().1;
    for (days, extended) in [(100, false), (400, false), (300, true)] {
        let extension = extend_kept(&pool, first, &order(&site), &day(days)).await;
        assert_eq!(extension.is_ok(), extended, "{days} days: {extension:?}");
    }
    // The author reads of the story that ended, never that a court asked, and
    // can contest its removal.
    let read = async || {
        let statements = site.own(owner, "/moderation/statements").await;
        statements["story_statements"][0].clone()
    };
    let statement = read().await;
    let end = statement["decided_at"].as_i64().map(|at| at + 184 * 86_400);
    assert_eq!(
        (&statement["withheld_nothing"], &statement["kept_until"]),
        (&json!(true), &json!(end))
    );
    let line = json!({"case_id": first, "kind": "story", "kept_until": end}).to_string();
    let export = site.export(owner).await;
    assert!(export.contains(&line), "{line}: {export}");
    site.contest(owner, json!({"case_id": first})).await;
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - 184 * 86400")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(read().await["kept_until"], Value::Null);
    assert!(!site.export(owner).await.contains("kept_removal"));

    site.delete_account(owner).await;
    site.run_outbox().await;
    let page = |website: Option<&str>| json!({"name": "Moss", "description": "", "website": website, "legal_notice": null});
    for (kind, case) in &cases {
        let (removal, _) = handed_out(&site, None, case).await.unwrap();
        let words = match kind.as_str() {
            "profile" => {
                json!({"handle": "moss", "name": "Moss", "bio": "Join us.", "goal": "A van.",
                       "links": "https://example.org/join", "title": "Mover",
                       "legal_notice": "Moss, 1 Fern Lane"})
            }
            "organisation" => page(Some("https://example.org")),
            "project" => page(None),
            signed => json!([format!("A {signed}.")]),
        };
        assert_eq!(
            (&removal["kind"], &removal["content"]["words"]),
            (&json!(kind), &words)
        );
    }

    after_184_days(&site).await;
    for (_, case) in &cases {
        let kept = handed_out(&site, None, case).await;
        assert_eq!(kept.err().as_deref(), (case != first).then_some(NOTHING));
    }
}

#[sqlx::test(migrations = false)]
async fn a_post_is_back_once_its_order_ends_and_its_copy_goes_unless_a_moderator_keeps_it(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    for (reference, keep) in [("AO-1", false), ("AO-2", true)] {
        let post = publish(&site.setup, &site.owner, reference).await;
        let entered = site.enter(reference, json!({"post_id": post})).await;
        let case = text(&entered["content"][0]["case_id"]);
        site.decide(&case, terrorist()).await;
        let read = async || {
            site.setup
                .send(common::get(&format!("/posts/{post}")))
                .await
        };
        assert_eq!(read().await.status, StatusCode::NOT_FOUND);
        assert!(site.keeps(&case).await);
        let path = text(&entered["order_id"]);
        let path = format!("/moderation/orders/{path}/end");
        let ends = json!({"ended": "violation_found", "keep": keep});
        site.staff("POST", &path, Some(ends)).await;
        assert_eq!(read().await.status, StatusCode::OK);
        assert_eq!(site.keeps(&case).await, keep);
    }
}
