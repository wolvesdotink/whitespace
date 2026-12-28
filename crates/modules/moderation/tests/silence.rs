//! Orders of authorities that forbid to tell the person of them.

use crate::common;

use axum::http::StatusCode;
use common::{
    SECOND, Site, account, guideline, hex, illegal, own_list, post, removal, reversal_removing,
    send_complaint_decision, statements,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_moderation::clear_contacts_now;
use ws_protocol::ContentId;

const DAY: i64 = 86_400;

/// The time of the database, by which the hub measures a silence.
async fn now(site: &Site) -> i64 {
    sqlx::query_scalar("SELECT floor(extract(epoch FROM now()))::bigint")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// Enters an order against `id`, received at `received_at`, that says nothing
/// before `silent_until`.
async fn enter(
    site: &Site,
    (kind, reference): (&str, &str),
    id: ContentId,
    received_at: i64,
    silent_until: Option<i64>,
) -> (StatusCode, Value) {
    let body = json!({
        "order": {
            "kind": kind, "authority": "Office of the Interior", "country": "DE",
            "cross_border": false, "reference": reference, "legal_basis": "Section 95a",
            "received_at": received_at, "category": (kind == "content").then_some("hate"),
            "territory": "Germany", "redress": "An action within a month",
        },
        "content": [{"post_id": id.to_text()}], "silent_until": silent_until,
    });
    let body = body.to_string().into_bytes();
    site.send("POST", "/moderation/orders", "staff moderate", body)
        .await
}

/// Says that a letter of the authority names another day for `order`.
async fn letter(site: &Site, order: &Value, until: i64, reference: &str) -> (StatusCode, Value) {
    let id = order["order_id"].as_str().unwrap_or_default();
    let body = json!({"silent_until": until, "reference": reference});
    let path = format!("/moderation/orders/{id}/silence");
    let body = body.to_string().into_bytes();
    site.send("POST", &path, "staff second", body).await
}

async fn round(site: &Site) {
    let round = clear_contacts_now(&site.state).await;
    round.unwrap_or_else(|err| panic!("{err}"));
}

#[sqlx::test(migrations = false)]
async fn a_silent_removal_is_read_and_contested_only_once_its_silence_is_over(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, reporter) = (account(1), account(10));
    let at = now(&site).await;
    for (reference, by_letter) in [("AO-1", true), ("AO-2", false)] {
        let id = post(reference);
        site.publish(id, author).await;
        let mut body = illegal(id);
        body["name"] = json!("Jo Weber");
        body["email"] = json!("jo@example.org");
        let (_, report) = site.report(reporter, &body).await;
        let told = (site.events().await.len(), site.notices().await.len());
        let read = statements(&site, author).await.len();
        let silent = Some(at + 30 * DAY);
        let (status, order) = enter(&site, ("content", reference), id, at - 60, silent).await;
        assert_eq!(status, StatusCode::CREATED, "{order}");
        let case_id = site.first_case().await;
        // A measure against the account would tell.
        for (measure, value) in [
            ("suspend_until", json!(at + 7 * DAY)),
            ("close_account", json!("grave")),
            ("delist_media", json!(true)),
        ] {
            let mut sanctioned = removal();
            sanctioned[measure] = value;
            let (status, answer) = site.decide(&case_id, "staff moderate", &sanctioned).await;
            let got = (status, answer["pointer"].as_str().unwrap_or_default());
            let pointer = format!("/{measure}");
            assert_eq!(got, (StatusCode::UNPROCESSABLE_ENTITY, &*pointer));
        }
        let (status, decided) = site.decide(&case_id, "staff moderate", &removal()).await;
        assert_eq!(status, StatusCode::CREATED, "{decided}");
        let view = (&decided["untold_until"], &decided["silent"]);
        assert_eq!(view, (&json!(silent), &json!(true)));

        // Half a year later the time to contest it has not begun.
        sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - $1")
            .bind(200 * DAY)
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        round(&site).await;
        let events = site.events().await;
        assert_eq!(events.len(), told.0 + 1);
        assert_eq!(events[told.0]["account"], Value::Null);
        assert_eq!(site.notices().await.len(), told.1);
        assert_eq!(statements(&site, author).await.len(), read);
        // Two reports of one second are in no fixed order.
        let own_report = async || {
            let mut own = own_list(&site, reporter, "reports").await;
            own.retain(|own| own["report_id"] == report["report_id"]);
            assert_eq!(own.len(), 1, "{own:?}");
            own.remove(0)
        };
        assert_eq!(own_report().await["decision"], Value::Null);
        let of_author = json!({"case_id": case_id, "explanation": "Why?"});
        let of_reporter = json!({"report_id": report["report_id"], "explanation": "Why?"});
        for (who, complaint) in [(author, &of_author), (reporter, &of_reporter)] {
            let (_, refused) = site.complain(who, complaint).await;
            assert_eq!(refused["code"], "decision_not_found", "{refused}");
        }

        if by_letter {
            for _ in 0..2 {
                let (status, ended) = letter(&site, &order, at - 60, "AO-1b").await;
                assert_eq!(status, StatusCode::OK, "{ended}");
                assert_eq!(ended["silent_until"], json!(at - 60));
            }
            let entries = site.logged().await.into_iter();
            let moved = entries.filter(|(_, action, _)| action == "order_silence");
            assert_eq!(moved.count(), 1);
        } else {
            let id = order["order_id"].as_str().unwrap_or_default();
            let path = format!("/moderation/orders/{id}/answer");
            let body = json!({"not_an_order": true}).to_string().into_bytes();
            let (status, ended) = site.send("POST", &path, "staff second", body).await;
            assert_eq!(status, StatusCode::OK, "{ended}");
        }
        for _ in 0..2 {
            round(&site).await;
            // Without an order there is no removal left to tell of, but its end.
            let removed = site.events().await.split_off(told.0 + 1);
            let removed: Vec<_> = removed.iter().map(|event| &event["account"]).collect();
            let fell = site.published("removal_fell", "case_id", "account").await;
            if by_letter {
                assert_eq!(
                    (removed, fell),
                    (vec![&json!(hex(author.as_bytes()))], vec![])
                );
            } else {
                assert_eq!((removed, fell), (vec![], vec![(case_id.clone(), author)]));
            }
            assert_eq!(site.notices().await.len(), told.1 + 1);
            assert_eq!(statements(&site, author).await.len(), read + 1);
        }
        let own = own_report().await;
        assert_eq!(own["decision"]["outcome"], "removed", "{own}");
        let named: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM moderation.reports WHERE name IS NOT NULL AND case_id =
                 (SELECT case_id FROM moderation.decisions ORDER BY told_at DESC NULLS LAST LIMIT 1)",
        )
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            named, 1,
            "who reported can be asked while it can be contested"
        );
        for (who, complaint) in [(author, &of_author), (reporter, &of_reporter)] {
            let (status, lodged) = site.complain(who, complaint).await;
            assert_eq!(status, StatusCode::CREATED, "{lodged}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_silence_has_a_day_that_the_law_allows_and_only_a_letter_moves_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let ids = ["terror", "content", "none"].map(post);
    for id in ids {
        site.publish(id, account(1)).await;
    }
    let at = now(&site).await;
    let refused = |answer: &(StatusCode, Value)| {
        let (status, answer) = answer;
        assert_eq!(*status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["pointer"], "/silent_until", "{answer}");
    };
    let received = at - DAY;
    // An hour more than the longest: the clock runs during the test.
    for (of, id, until) in [
        (("terrorist", "AO-1"), ids[0], received + 42 * DAY + 1),
        (("content", "AO-2"), ids[1], at + 184 * DAY + 3600),
        (("content", "AO-2"), ids[1], at - 1),
    ] {
        refused(&enter(&site, of, id, received, Some(until)).await);
    }
    let first = received + 42 * DAY;
    let (status, terror) = enter(&site, ("terrorist", "AO-1"), ids[0], received, Some(first)).await;
    assert_eq!(status, StatusCode::CREATED, "{terror}");
    let far = at + 184 * DAY;
    let (_, content) = enter(&site, ("content", "AO-2"), ids[1], received, Some(far)).await;
    let (_, none) = enter(&site, ("content", "AO-3"), ids[2], received, None).await;
    assert_eq!(content["silent_until"], json!(far));
    // The same order without the day keeps it, and with another is not the same.
    let (status, again) = enter(&site, ("content", "AO-2"), ids[1], received, None).await;
    assert_eq!((status, &again), (StatusCode::OK, &content));
    let (_, other) = enter(&site, ("content", "AO-2"), ids[1], received, Some(far - 1)).await;
    assert_eq!(other["code"], "order_entered");

    // Earlier and back does not use up more than the one time that is allowed.
    refused(&letter(&site, &terror, first + 42 * DAY + 1, "AO-1b").await);
    for (until, reference) in [(first - DAY, "AO-1b"), (first + 41 * DAY, "AO-1c")] {
        for _ in 0..2 {
            let (status, moved) = letter(&site, &terror, until, reference).await;
            assert_eq!(status, StatusCode::OK, "{moved}");
            let got = (&moved["silent_until"], &moved["silence_reference"]);
            assert_eq!(got, (&json!(until), &json!(reference)));
        }
    }
    refused(&letter(&site, &terror, first + 42 * DAY, "AO-1d").await);
    refused(&letter(&site, &content, at + 184 * DAY + 3600, "AO-2b").await);
    refused(&letter(&site, &content, at - 2 * DAY, "AO-2b").await);
    let (_, unsaid) = letter(&site, &content, far, " ").await;
    assert_eq!(unsaid["pointer"], "/reference", "{unsaid}");
    // An order that said nothing of silence gets one while nobody was told.
    let queue = site.queue().await;
    let of_none = queue
        .iter()
        .find(|case| case["content"]["post_id"] == ids[2].to_text());
    let case_id = of_none.and_then(|case| case["case_id"].as_str());
    let case_id = case_id.unwrap_or_default();
    let (status, _) = site.decide(case_id, "staff moderate", &removal()).await;
    assert_eq!(status, StatusCode::CREATED);
    refused(&letter(&site, &none, far, "AO-3b").await);
    // Nor does one that is over get any, though nobody decided.
    let (_, ended) = enter(&site, ("content", "AO-4"), ids[1], received, None).await;
    let id = ended["order_id"].as_str().unwrap_or_default();
    let (path, body) = (
        format!("/moderation/orders/{id}/end"),
        json!({"ended": "withdrawn"}),
    );
    let body = body.to_string().into_bytes();
    let (status, _) = site.send("POST", &path, "staff second", body).await;
    assert_eq!(status, StatusCode::OK);
    refused(&letter(&site, &ended, far, "AO-4b").await);

    let entries = site.logged().await.into_iter();
    let moved = entries.filter(|(_, action, _)| action == "order_silence");
    let moved: Vec<_> = moved.map(|(who, _, id)| (who, json!(hex(&id)))).collect();
    assert_eq!(
        moved,
        vec![(SECOND.to_vec(), terror["order_id"].clone()); 2]
    );
    let unknown = json!({"order_id": "0".repeat(32)});
    let (status, _) = letter(&site, &unknown, far, "AO-5").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn a_reversal_removes_nothing_that_nobody_may_tell_of(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("kept");
    site.publish(id, account(1)).await;
    let (_, report) = site.report(account(10), &guideline(id)).await;
    let kept = json!({"outcome": "no_action", "explanation": "Satire."});
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &kept).await;
    let complaint = json!({"report_id": report["report_id"], "explanation": "It is not."});
    let (_, lodged) = site.complain(account(10), &complaint).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let at = now(&site).await;
    enter(&site, ("content", "AO-1"), id, at - 60, Some(at + DAY)).await;

    let body = reversal_removing();
    let (status, refused) = send_complaint_decision(&site, complaint, "staff second", &body).await;
    let got = (status, refused["code"].as_str());
    let expected = (StatusCode::UNPROCESSABLE_ENTITY, Some("reversal_not_built"));
    assert_eq!(got, expected, "{refused}");
}
