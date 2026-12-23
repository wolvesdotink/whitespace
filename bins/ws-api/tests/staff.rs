//! Staff in the complete application: one key that is both an account's
//! device key and a staff key signs for each only in its own domain, and a
//! hub started with `WS_STAFF_FIRST_OWNER_KEY` lets its first owner enrol
//! staff, who as a moderator read and decide a case into the log, and the
//! decision withholds the reported post and lists its media at once, and
//! the outbox takes the bytes off the provider, also after the author's
//! account was deleted. The author reads the statement of reasons until
//! that deletion. The staff, moderation, posts and media modules' own tests cover
//! the rest.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Setup, hex, request};
use common::staff::{enrolled_owner, staff_call};
use common::storage::{photo_post, start_hosted};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{Dispatcher, DispatcherConfig};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_protocol::{AccountId, ContentId};
use ws_staff::{Chain, FirstOwner};

#[sqlx::test(migrations = false)]
async fn staff_and_account_signatures_never_pass_for_each_other(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let device = setup.device().await;
    let staff =
        match ws_staff::enrol_first_owner(setup.state.pool(), device.key.verifying_key()).await {
            Ok(FirstOwner::Enrolled(staff)) => AccountId::from_bytes(*staff.as_bytes()),
            other => panic!("{other:?}"),
        };
    // Each request names the principal that the route's verifier looks the
    // key up for, so only the domain differs from a request that passes.
    for (label, domain, principal, path, expected) in [
        (
            "staff for staff",
            RequestDomain::Staff,
            staff,
            "/staff/me",
            StatusCode::OK,
        ),
        (
            "account for staff",
            RequestDomain::Account,
            staff,
            "/staff/me",
            StatusCode::UNAUTHORIZED,
        ),
        (
            "account for account",
            RequestDomain::Account,
            device.account,
            "/costs/usage",
            StatusCode::OK,
        ),
        (
            "staff for account",
            RequestDomain::Staff,
            device.account,
            "/costs/usage",
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let signature = RequestSignature::sign_in(
            domain,
            &device.key,
            principal,
            &setup.audience,
            &HttpRequest::new("GET", path, "", b""),
            setup.now(),
            RequestNonce::generate().unwrap_or_else(|err| panic!("{err}")),
        )
        .unwrap_or_else(|err| panic!("{err}"))
        .to_header_value();
        let reply = setup
            .send(request("GET", path, String::new(), Some(&signature)))
            .await;
        assert_eq!(reply.status, expected, "{label}: {:?}", reply.body);
    }
}

#[sqlx::test(migrations = false)]
async fn the_first_owner_enrols_a_moderator_who_removes_a_reported_post_and_the_log_holds_it(
    pool: PgPool,
) {
    let generate =
        || SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let (owner, moderator) = (generate(), generate());
    let (setup, _hosted, _dir) = start_hosted(&pool, Some(owner.verifying_key())).await;
    // The start enrolled the key, so applying the setting again finds it.
    let owner_id = enrolled_owner(&setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let enrolment = json!({
        "key": URL_SAFE_NO_PAD.encode(moderator.verifying_key().as_bytes()),
        "roles": ["moderator"],
    });
    let (status, body) =
        staff_call(&setup, by_owner, "POST", "/staff/members", Some(enrolment)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let moderator_id = body["staff"].as_str().unwrap_or_default().to_owned();
    // An account publishes a photo and another reports it. The reporter
    // posts the same bytes in a post of their own.
    let (author, reporter) = (setup.device().await, setup.device().await);
    // A PNG of 64 by 64 pixels, for the square image block.
    let photo = common::images::png(83 + 64 * 193 + 5, 1);
    let post_id = photo_post(&setup, &author, &photo).await;
    let post_path = format!("/posts/{post_id}");
    let same_bytes = format!("/posts/{}", photo_post(&setup, &reporter, &photo).await);
    let object = format!(
        "/hosted-storage/v1/objects/{}",
        ContentId::of(&photo).to_text()
    );
    assert_eq!(
        setup.send(common::get(&object)).await.status,
        StatusCode::OK
    );
    let report = json!({"post_id": post_id, "category": "spam", "ground": "guideline",
                        "explanation": "The same advert ten times a day."})
    .to_string();
    let report_request = || setup.signed(&reporter, "POST", "/moderation/reports", &report);
    assert_eq!(
        setup.send(report_request()).await.status,
        StatusCode::CREATED
    );

    let by_moderator = (&moderator, moderator_id.as_str());
    let (status, queue) = staff_call(&setup, by_moderator, "GET", "/moderation/cases", None).await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    let case_id = queue["cases"][0]["case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let path = format!("/moderation/cases/{case_id}");
    let (status, case) = staff_call(&setup, by_moderator, "GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{case}");
    let decision = json!({"outcome": "removed", "ground": "illegal",
                          "law": "Section 130 of the Criminal Code", "delist_media": true,
                          "explanation": "The photo calls for violence against a group."});
    let decide = format!("{path}/decision");
    let (status, decided) = staff_call(&setup, by_moderator, "POST", &decide, Some(decision)).await;
    assert_eq!(
        (status, &decided["withheld"]),
        (StatusCode::CREATED, &json!(true)),
        "{decided}"
    );
    // The post is withheld with the answer, so a report of it is refused
    // as for any post that is not published, and the author's deletion
    // changes nothing.
    assert_eq!(
        setup.send(common::get(&post_path)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        setup.send(report_request()).await.status,
        StatusCode::NOT_FOUND
    );
    let deletion = setup
        .send(setup.signed(&author, "DELETE", &post_path, ""))
        .await;
    assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    // The moderator reads the post with the photo's manifest, and that the
    // photo is delisted.
    let read = format!("{path}/post");
    let (_, held) = staff_call(&setup, by_moderator, "GET", &read, None).await;
    assert!(held["manifest"].is_string(), "{held}");
    assert_eq!(held["delisted"], json!([ContentId::of(&photo).to_text()]));
    let image = format!("{path}/images/{}", ContentId::of(&photo).to_text());
    let (status, _) = staff_call(&setup, by_moderator, "GET", &image, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The decision listed the photo in its own transaction: with no
    // delivery yet, the hub grants the bytes to nobody.
    let grant_body = json!({"content_id": ContentId::of(&photo).to_text(), "size": photo.len(),
                            "media_type": 1, "role": 1})
    .to_string();
    let refused = setup
        .send(setup.signed(&reporter, "POST", "/media/grants", &grant_body))
        .await;
    assert_eq!(
        (refused.status, &refused.json()["code"]),
        (StatusCode::FORBIDDEN, &json!("delisted"))
    );
    // The author reads the statement of the removal, by a signature of
    // their device, until their account is deleted.
    let statements = || setup.call(&author, "GET", "/moderation/statements");
    let read = statements().await;
    assert_eq!(
        (read.status, &read.json()["statements"][0]["case_id"]),
        (StatusCode::OK, &json!(case_id))
    );
    // The author's account is deleted and every module erases it before
    // the removal reaches the media module.
    let reply = setup.send(setup.deletion(&author)).await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
    assert_eq!(statements().await.status, StatusCode::UNAUTHORIZED);
    let delivery = |due: &'static str| {
        sqlx::query(
            "UPDATE ws_core.deliveries SET next_attempt_at = now() + $1::interval
             WHERE handler = 'media.delist_removed_media'",
        )
        .bind(due)
        .execute(setup.state.pool())
    };
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let dispatcher = Dispatcher::new(
        ws_app::handler_state(setup.state.pool().clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let run = || async {
        dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    };
    delivery("1 day")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    run().await;
    let erased: i64 = sqlx::query_scalar("SELECT count(*) FROM media.manifests WHERE account = $1")
        .bind(&author.account.as_bytes()[..])
        .fetch_one(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(erased, 0);
    assert_eq!(
        setup.send(common::get(&object)).await.status,
        StatusCode::OK
    );
    delivery("0 seconds")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    run().await;
    // The provider no longer serves the photo, and the other post that
    // shows the same bytes tells its viewers so, without the photo's hints.
    assert_eq!(
        setup.send(common::get(&object)).await.status,
        StatusCode::NOT_FOUND
    );
    let other = setup.send(common::get(&same_bytes)).await;
    let other_post = other.json();
    assert_eq!(
        (
            other.status,
            &other_post["delisted"],
            &other_post["display_hints"]
        ),
        (
            StatusCode::OK,
            &json!([ContentId::of(&photo).to_text()]),
            &json!([])
        )
    );

    // Somebody else's read of the post is an entry of its own.
    let read = format!("{path}/post");
    staff_call(&setup, by_owner, "GET", &read, None).await;

    let (status, log) = staff_call(&setup, by_owner, "GET", "/staff/log", None).await;
    let entry = |i: usize| {
        let entry = &log["entries"][i];
        (
            entry["actor"].clone(),
            entry["action"].clone(),
            entry["resource"].clone(),
        )
    };
    assert_eq!(status, StatusCode::OK, "{log}");
    assert_eq!(
        [0, 1, 2, 3, 4, 5, 6].map(entry),
        [
            (json!(owner_id), json!("case_read"), json!(case_id)),
            (json!(moderator_id), json!("case_read"), json!(case_id)),
            (json!(moderator_id), json!("case_read"), json!(case_id)),
            (json!(moderator_id), json!("media_delist"), json!(case_id)),
            (json!(moderator_id), json!("case_decide"), json!(case_id)),
            (json!(moderator_id), json!("case_read"), json!(case_id)),
            (json!(owner_id), json!("enrol_member"), json!(moderator_id)),
        ]
    );
    let head = match ws_staff::check_log(setup.state.pool()).await.ok() {
        Some(Chain::Intact { head: Some(head) }) => json!(hex(&head)),
        other => panic!("{other:?}"),
    };
    assert_eq!(log["head"], head);
}

#[sqlx::test(migrations = false)]
async fn a_moderator_reads_the_comment_of_a_case_in_each_state_with_the_bytes_the_list_served(
    pool: PgPool,
) {
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let setup = Setup::start_with_owner(pool, owner.verifying_key()).await;
    let owner_id = enrolled_owner(&setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let (author, writer, reporter) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let post = publish(&setup, &author, "A walk by the sea.").await;
    let envelope = comment(&writer, &post, "You took the long way round again.");
    let id = comment_id(&envelope);
    assert_eq!(
        send(&setup, &writer, &envelope).await.status,
        StatusCode::ACCEPTED
    );
    assert_eq!(review(&setup).await.decided, 1);
    let list = setup
        .send(common::get(&format!("/comments/by-post/{post}")))
        .await
        .json();
    let served = &list["comments"][0];
    assert_eq!(served["comment_id"], json!(id));
    let report = json!({"post_id": post, "comment_id": id, "category": "harassment",
                        "ground": "guideline", "explanation": "Follows me under every post."})
    .to_string();
    let reported = setup
        .send(setup.signed(&reporter, "POST", "/moderation/reports", &report))
        .await;
    assert_eq!(reported.status, StatusCode::CREATED);
    let (_, queue) = staff_call(&setup, by_owner, "GET", "/moderation/cases", None).await;
    let case_id = queue["cases"][0]["case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut expected = json!({"writer": hex(writer.account.as_bytes()), "state": "published",
                              "comment": served["comment"], "record": served["record"],
                              "published_at": served["published_at"],
                              "directory": list["directory"]});
    for state in ["published", "hidden", "withheld", "deleted"] {
        match state {
            "hidden" => {
                let hiding = format!("/comments/{id}/hidden");
                let hid = setup.send(setup.signed(&author, "PUT", &hiding, "")).await;
                assert_eq!(hid.status, StatusCode::NO_CONTENT);
            }
            "withheld" => {
                let removal = json!({"outcome": "removed", "ground": "guideline",
                                     "rule": "harassment", "explanation": "Harassment."});
                let decide = format!("/moderation/cases/{case_id}/decision");
                let (status, body) =
                    staff_call(&setup, by_owner, "POST", &decide, Some(removal)).await;
                assert_eq!(status, StatusCode::CREATED, "{body}");
            }
            "deleted" => {
                let deleted = setup
                    .call(&writer, "DELETE", &format!("/comments/{id}"))
                    .await;
                assert_eq!(deleted.status, StatusCode::NO_CONTENT);
            }
            _ => {}
        }
        expected["state"] = json!(state);
        let path = format!("/moderation/cases/{case_id}/comment");
        let (status, answer) = staff_call(&setup, by_owner, "GET", &path, None).await;
        assert_eq!((status, &answer), (StatusCode::OK, &expected), "{state}");
    }
    // The case is not about the post the comment stands under.
    let path = format!("/moderation/cases/{case_id}/post");
    let (status, answer) = staff_call(&setup, by_owner, "GET", &path, None).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::NOT_FOUND, &json!("post_not_found"))
    );
    // One entry `case_read` stands for reads of the comment that follow each
    // other, and a decision ends that. Each opening of the case writes its
    // own, which the read of its comment joins for a minute.
    let logged = || async {
        let (_, log) = staff_call(&setup, by_owner, "GET", "/staff/log", None).await;
        let entries = log["entries"].as_array().cloned().unwrap_or_default();
        entries
            .iter()
            .filter(|entry| entry["resource"] == json!(case_id))
            .map(|entry| entry["action"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    let mut expected = vec!["case_read", "case_decide", "case_read"];
    assert_eq!(logged().await, expected);
    let case = format!("/moderation/cases/{case_id}");
    let comment = format!("{case}/comment");
    for (label, path, later, writes) in [
        ("the case, opened again", &case, 0, true),
        ("its comment", &comment, 0, false),
        ("its comment a minute later", &comment, 61, true),
        ("the case, opened at once", &case, 0, true),
    ] {
        sqlx::query("UPDATE staff.clock SET value = value + $1")
            .bind(later)
            .execute(setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        staff_call(&setup, by_owner, "GET", path, None).await;
        if writes {
            expected.insert(0, "case_read");
        }
        assert_eq!(logged().await, expected, "{label}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_moderator_reads_the_post_of_a_case_in_each_state_with_the_bytes_everyone_got(
    pool: PgPool,
) {
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let setup = Setup::start_with_owner(pool, owner.verifying_key()).await;
    let owner_id = enrolled_owner(&setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let (author, reporter) = (setup.device().await, setup.device().await);
    let mut cases = Vec::new();
    for text in ["A call for violence.", "Another one.", "And one more."] {
        let post = publish(&setup, &author, text).await;
        let report = json!({"post_id": post, "category": "hate", "ground": "guideline",
                            "explanation": "It calls for violence."});
        let request = setup.signed(
            &reporter,
            "POST",
            "/moderation/reports",
            &report.to_string(),
        );
        assert_eq!(setup.send(request).await.status, StatusCode::CREATED);
        let (_, queue) = staff_call(&setup, by_owner, "GET", "/moderation/cases", None).await;
        let case = queue["cases"].as_array().and_then(|cases| cases.last());
        let case_id = case.unwrap_or(&Value::Null)["case_id"].clone();
        cases.push((
            format!("/posts/{post}"),
            case_id.as_str().unwrap_or_default().to_owned(),
        ));
    }
    let [removed, deleted, left] = &cases[..] else {
        panic!("{cases:?}")
    };
    let read = async |case_id: &str| {
        let path = format!("/moderation/cases/{case_id}/post");
        let (status, answer) = staff_call(&setup, by_owner, "GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    };
    let served = setup.send(common::get(&removed.0)).await.json();
    let account = hex(author.account.as_bytes());
    let mut expected = json!({"author": account, "state": "published", "post": served["post"],
                              "record": served["publication"], "manifest": null, "delisted": [],
                              "directory": served["directory"]});
    assert_eq!(read(&removed.1).await, expected);
    let removal = json!({"outcome": "removed", "ground": "guideline", "rule": "hate",
                         "explanation": "It calls for violence."});
    let decide = format!("/moderation/cases/{}/decision", removed.1);
    let (status, body) = staff_call(&setup, by_owner, "POST", &decide, Some(removal)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    expected["state"] = json!("withheld");
    assert_eq!(read(&removed.1).await, expected);
    for (path, _) in [removed, deleted] {
        let deletion = setup.call(&author, "DELETE", path).await;
        assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    }
    expected["state"] = json!("withheld_deleted");
    assert_eq!(read(&removed.1).await, expected);
    let gone = json!({"author": account, "state": "gone", "post": null, "record": null,
                      "manifest": null, "delisted": [],
                      "directory": {"key_standings": [], "hub_key_certificates": []}});
    assert_eq!(read(&deleted.1).await["state"], "deleted");
    // The author's account goes, and no handler has erased the posts yet.
    let reply = setup.send(setup.deletion(&author)).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    assert_eq!(read(&left.1).await, gone);
    let (_, log) = staff_call(&setup, by_owner, "GET", "/staff/log", None).await;
    assert_eq!(
        (&log["entries"][0]["action"], &log["entries"][0]["resource"]),
        (&json!("case_read"), &json!(left.1))
    );
}

#[sqlx::test(migrations = false)]
async fn a_moderator_reads_the_comment_of_a_deleted_account_as_gone_before_it_is_erased(
    pool: PgPool,
) {
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let setup = Setup::start_with_owner(pool.clone(), owner.verifying_key()).await;
    let owner_id = enrolled_owner(&setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let (author, writer) = (setup.device().await, setup.device().await);
    let post = publish(&setup, &author, "A walk by the sea.").await;
    let envelope = comment(&writer, &post, "You took the long way round again.");
    let id = comment_id(&envelope);
    assert_eq!(
        send(&setup, &writer, &envelope).await.status,
        StatusCode::ACCEPTED
    );
    assert_eq!(review(&setup).await.decided, 1);
    let report = json!({"post_id": post, "comment_id": id, "category": "harassment",
                        "ground": "guideline", "explanation": "Follows me under every post."})
    .to_string();
    let reported = setup
        .send(setup.signed(&author, "POST", "/moderation/reports", &report))
        .await;
    assert_eq!(reported.status, StatusCode::CREATED);
    let (_, queue) = staff_call(&setup, by_owner, "GET", "/moderation/cases", None).await;
    let case_id = queue["cases"][0]["case_id"].as_str().unwrap_or_default();
    let path = format!("/moderation/cases/{case_id}/comment");
    let (_, before) = staff_call(&setup, by_owner, "GET", &path, None).await;
    assert_eq!(before["state"], json!("published"));

    let account = hex(writer.account.as_bytes());
    let deleted = setup.send(setup.deletion(&writer)).await;
    assert_eq!(deleted.status, StatusCode::ACCEPTED);
    // No handler ran: the comments module still holds the row.
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM comments.comments")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);
    let (status, answer) = staff_call(&setup, by_owner, "GET", &path, None).await;
    let mut gone = json!({"writer": account, "state": "gone", "comment": null, "record": null,
                      "published_at": null,
                      "directory": {"key_standings": [], "hub_key_certificates": []}});
    assert_eq!((status, &answer), (StatusCode::OK, &gone));
    // The same once this module's handler ran and that of the comments did not.
    sqlx::query("UPDATE moderation.cases SET author = NULL")
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    gone["writer"] = Value::Null;
    let (status, answer) = staff_call(&setup, by_owner, "GET", &path, None).await;
    assert_eq!((status, answer), (StatusCode::OK, gone));
}

#[sqlx::test(migrations = false)]
async fn finance_enters_costs_and_the_public_read_shows_them(pool: PgPool) {
    let generate =
        || SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let (owner, finance, moderator, operator, nobody) =
        (generate(), generate(), generate(), generate(), generate());
    let setup = Setup::start_with_owner(pool, owner.verifying_key()).await;
    let owner_id = enrolled_owner(&setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let enrol = |key: &SigningKey, roles: &[&str]| {
        let body = json!({
            "key": URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes()),
            "roles": roles,
        });
        body
    };
    let (_, body) = staff_call(
        &setup,
        by_owner,
        "POST",
        "/staff/members",
        Some(enrol(&finance, &["finance"])),
    )
    .await;
    let finance_id = body["staff"].as_str().unwrap_or_default().to_owned();
    let by_finance = (&finance, finance_id.as_str());

    let (_, body) = staff_call(
        &setup,
        by_owner,
        "POST",
        "/staff/members",
        Some(enrol(&moderator, &["moderator"])),
    )
    .await;
    let moderator_id = body["staff"].as_str().unwrap_or_default().to_owned();
    let by_moderator = (&moderator, moderator_id.as_str());

    let (_, body) = staff_call(
        &setup,
        by_owner,
        "POST",
        "/staff/members",
        Some(enrol(&operator, &["operator"])),
    )
    .await;
    let operator_id = body["staff"].as_str().unwrap_or_default().to_owned();
    let by_operator = (&operator, operator_id.as_str());

    let (_, body) = staff_call(
        &setup,
        by_owner,
        "POST",
        "/staff/members",
        Some(enrol(&nobody, &[])),
    )
    .await;
    let nobody_id = body["staff"].as_str().unwrap_or_default().to_owned();
    let by_nobody = (&nobody, nobody_id.as_str());

    // Finance enters a cost and a correction.
    let entries = json!({"entries": [
        {"id": "2024-11-servers", "month": "2024-11", "category": "infrastructure",
         "amount": "182.40", "currency": "EUR", "note": "invoice R-4711"},
        {"id": "2024-11-servers-credit", "corrects": "2024-11-servers",
         "amount": "-20.00", "currency": "EUR", "note": "credit note G-12"},
    ]});
    let (status, body) = staff_call(
        &setup,
        by_finance,
        "POST",
        "/costs/entries",
        Some(entries.clone()),
    )
    .await;
    assert_eq!(
        (status, body["added"].as_u64()),
        (StatusCode::CREATED, Some(2)),
        "{body}"
    );
    assert_eq!(body["already"].as_u64(), Some(0));

    // The public read shows them.
    let months = setup
        .send(common::get("/costs/months?before=2024-12"))
        .await;
    assert_eq!(months.status, StatusCode::OK);
    let month = &months.json()["months"][0];
    assert_eq!(month["month"], json!("2024-11"));
    assert_eq!(month["total_cost_minor"], json!("16240"));
    assert_eq!(month["categories"][0]["category"], json!("infrastructure"));
    assert_eq!(month["categories"][0]["amount_minor"], json!("16240"));

    // A second request with the same entries adds nothing.
    let (status, body) =
        staff_call(&setup, by_finance, "POST", "/costs/entries", Some(entries)).await;
    assert_eq!(
        (status, body["added"].as_u64()),
        (StatusCode::OK, Some(0)),
        "{body}"
    );
    assert_eq!(body["already"].as_u64(), Some(2));

    // One bad entry among good ones adds none and names itself.
    let bad = json!({"entries": [
        {"id": "2024-12-ok", "month": "2024-12", "category": "other",
         "amount": "1.00", "currency": "EUR"},
        {"id": "2024-11-servers", "month": "2024-11", "category": "infrastructure",
         "amount": "999.00", "currency": "EUR"},
    ]});
    let (status, body) = staff_call(&setup, by_finance, "POST", "/costs/entries", Some(bad)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], json!("entry_conflict"));
    assert_eq!(body["pointer"].as_str(), Some("/entries/1/id"), "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(
        !detail.contains("2024-11-servers"),
        "no entry id in the detail: {detail}"
    );
    assert!(!detail.contains("999"), "no amount in the detail: {detail}");

    // The ledger holds what it held before: the good entry was not stored.
    let months_after = setup
        .send(common::get("/costs/months?before=2025-01"))
        .await;
    assert_eq!(months_after.status, StatusCode::OK);
    let after = &months_after.json()["months"];
    assert_eq!(
        after[0]["month"],
        json!("2024-11"),
        "only the original month"
    );
    assert_eq!(
        after[0]["total_cost_minor"],
        json!("16240"),
        "the total did not change"
    );
    let has_december = after
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .any(|m| m["month"] == json!("2024-12"));
    assert!(!has_december, "no December month was added");

    // Finance lists the month's entries, notes included; the day is the
    // database's.
    let path = "/costs/entries?month=2024-11";
    let (status, mut page) = staff_call(&setup, by_finance, "GET", path, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for entry in page["entries"].as_array_mut().into_iter().flatten() {
        let day = entry["entered_on"].take();
        assert!(day.as_str().and_then(ws_core::parse_day).is_some(), "{day}");
    }
    assert_eq!(
        page,
        json!({"next_after": null, "entries": [
            {"id": "2024-11-servers-credit", "category": "infrastructure", "kind": "correction",
             "amount": "-20.00", "currency": "EUR", "corrects": "2024-11-servers",
             "note": "credit note G-12", "entered_on": null},
            {"id": "2024-11-servers", "category": "infrastructure", "kind": "cost",
             "amount": "182.40", "currency": "EUR", "corrects": null,
             "note": "invoice R-4711", "entered_on": null},
        ]})
    );
    for (query, code) in [
        ("", "invalid_month"),
        ("?month=2024-13", "invalid_month"),
        ("?month=2024-11&month=2024-10", "invalid_month"),
        ("?month=2024-11&after=a%20b", "malformed"),
        ("?month=2024-11&after=a&after=b", "malformed"),
    ] {
        let path = format!("/costs/entries{query}");
        let (status, body) = staff_call(&setup, by_finance, "GET", &path, None).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some(code)),
            "{query}: {body}"
        );
    }
    // Without a signature nobody reads them.
    let unsigned = setup.send(common::get(path)).await;
    assert_eq!(unsigned.status, StatusCode::UNAUTHORIZED);

    // A moderator, an operator and a member without roles get 403.
    let empty = json!({"entries": [
        {"id": "test", "month": "2024-12", "category": "other",
         "amount": "1.00", "currency": "EUR"},
    ]});
    for (label, caller) in [
        ("moderator", by_moderator),
        ("operator", by_operator),
        ("no roles", by_nobody),
    ] {
        let (status, body) = staff_call(
            &setup,
            caller,
            "POST",
            "/costs/entries",
            Some(empty.clone()),
        )
        .await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("missing_permission")),
            "{label}: {body}"
        );
        let (status, body) = staff_call(&setup, caller, "GET", path, None).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("missing_permission")),
            "{label}: {body}"
        );
    }

    // The staff log holds costs_enter for the first request and nothing of
    // the amount or the note. No entry for the second (all-already) request.
    let (status, log) = staff_call(&setup, by_owner, "GET", "/staff/log", None).await;
    assert_eq!(status, StatusCode::OK, "{log}");
    let entries = log["entries"].as_array().unwrap_or_else(|| panic!("{log}"));
    let costs_entries: Vec<&Value> = entries
        .iter()
        .filter(|e| e["action"] == "costs_enter")
        .collect();
    assert_eq!(
        costs_entries.len(),
        1,
        "one log entry for the first request"
    );
    let log_entry = costs_entries[0];
    assert_eq!(log_entry["actor"], json!(finance_id));
    assert_eq!(log_entry["resource"], json!("00"));
    // The entry has these members and no other, so it has no place for an
    // amount or a note. Searching its text for their digits would fail
    // whenever the time or the hash happens to hold them.
    let mut members: Vec<&str> = log_entry
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    members.sort_unstable();
    assert_eq!(
        members,
        ["action", "actor", "at", "hash", "resource", "seq"],
        "{log_entry}"
    );

    // A page holds 100 entries and names where the next one starts.
    let many: Vec<Value> = (0..101)
        .map(|n| {
            json!({"id": format!("many-{n:03}"), "month": "2024-10", "category": "other",
                   "amount": "1.00", "currency": "EUR"})
        })
        .collect();
    let many = json!({ "entries": many });
    staff_call(&setup, by_finance, "POST", "/costs/entries", Some(many)).await;
    for (after, held, next) in [
        ("", 100, json!("many-001")),
        ("&after=many-001", 1, json!(null)),
    ] {
        let path = format!("/costs/entries?month=2024-10{after}");
        let (_, page) = staff_call(&setup, by_finance, "GET", &path, None).await;
        let entries = page["entries"].as_array().map(Vec::len);
        assert_eq!(
            (entries, &page["next_after"]),
            (Some(held), &next),
            "{after}"
        );
    }
}
