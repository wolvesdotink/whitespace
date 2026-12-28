//! Orders of authorities for information about a person: what an owner enters,
//! and that the person hears of it from an owner alone.

use crate::common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::{MODERATOR, SECOND, Site, Standings, account, export, hex, own_list, unhex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::AccountId;

const RECEIVED: i64 = 1_767_225_600;
const DAY: i64 = 86_400;

fn order(reference: &str) -> Value {
    json!({"order": {
        "authority": "Public prosecutor of Example", "country": "DE", "reference": reference,
        "legal_basis": "Section 22 of the TDDDG", "received_at": RECEIVED, "deadline_at": null,
        "redress": "A complaint to the court of Example",
    }})
}

/// Sends `body` as `signature` to `/moderation/information-orders{path}`.
async fn send(site: &Site, path: &str, signature: &str, body: &Value) -> (StatusCode, Value) {
    let path = format!("/moderation/information-orders{path}");
    let body = body.to_string().into_bytes();
    site.send("POST", &path, signature, body).await
}

/// Records, as the command does, that `sections` of `of` went out for `order`.
async fn gave(site: &Site, order: &Value, of: AccountId, sections: &[&str]) -> bool {
    let id = unhex(order["order_id"].as_str().unwrap_or_default()).unwrap_or_default();
    let id = <[u8; 16]>::try_from(id).unwrap_or_default();
    let mut tx = site.pool.begin().await.unwrap();
    let given = ws_moderation::information::gave(&mut tx, &Standings, id, &of, sections);
    let given = given.await.unwrap();
    tx.commit().await.unwrap();
    given
}

async fn now(site: &Site) -> i64 {
    let now = sqlx::query_scalar("SELECT floor(extract(epoch FROM now()))::bigint");
    now.fetch_one(&site.pool).await.unwrap()
}

/// Whether anything `by` reads or gets says that an authority asked about them.
async fn knows(site: &Site, by: AccountId) -> bool {
    let events = site.published("data_given", "order_id", "account").await;
    events.iter().any(|(_, account)| *account == by)
        || !own_list(site, by, "disclosures").await.is_empty()
        || export(site, by)
            .await
            .iter()
            .any(|record| record["kind"] == "disclosure")
}

#[sqlx::test(migrations = false)]
async fn an_export_holds_more_disclosures_than_a_page(pool: PgPool) {
    let site = Site::start(pool).await;
    send(&site, "", "staff moderate", &order("StA-0")).await;
    sqlx::raw_sql(
        "INSERT INTO moderation.information_orders (order_id, authority, country, reference,
             legal_basis, received_at, redress, staff, entered_at, answered_at, answered_by,
             told_at, told_by)
         SELECT decode(lpad(to_hex(n), 32, '0'), 'hex'), 'x', 'DE', n::text, 'x', 1, 'x', staff, 1, 1,
                staff, 1, staff
         FROM moderation.information_orders, generate_series(1, 51) n;
         INSERT INTO moderation.information_given
         SELECT order_id, decode(repeat('01', 16), 'hex'), '{identity}', 1
         FROM moderation.information_orders WHERE told_at IS NOT NULL",
    )
    .execute(&site.pool)
    .await
    .unwrap();
    let person = account(1);
    let exported = export(&site, person).await;
    let ids: BTreeSet<_> = exported
        .iter()
        .map(|record| record["data"]["order_id"].to_string())
        .collect();
    assert_eq!((exported.len(), ids.len()), (51, 51));
}

#[sqlx::test(migrations = false)]
async fn the_person_hears_of_what_was_given_from_an_owner_alone(pool: PgPool) {
    let site = Site::start(pool).await;
    let person = account(1);
    let mut body = order("StA-1");
    let day = now(&site).await + 30 * DAY;
    body["silent_until"] = json!(day);
    let (status, entered) = send(&site, "", "staff moderate", &body).await;
    assert_eq!(status, StatusCode::CREATED, "{entered}");
    assert_eq!(
        (&entered["given"], &entered["order"]),
        (&json!([]), &body["order"])
    );
    let again = send(&site, "", "staff second", &body).await;
    assert_eq!(again, (StatusCode::OK, entered.clone()));
    let id = entered["order_id"].as_str().unwrap_or_default().to_owned();
    let (answer, tell) = (format!("/{id}/answer"), format!("/{id}/tell"));
    let silence = format!("/{id}/silence");

    assert!(gave(&site, &entered, person, &["profiles"]).await);
    assert!(gave(&site, &entered, person, &["identity"]).await);
    let gone = account(3);
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&gone.as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap();
    assert!(
        !gave(&site, &entered, gone, &["identity"]).await,
        "its id would stay at the order, which the deletion forgot it from already"
    );
    let real = json!({"not_an_order": false});
    let (_, answered) = send(&site, &answer, "staff moderate", &real).await;
    let given = &answered["given"][0];
    assert_eq!(given["account"], hex(person.as_bytes()));
    assert_eq!(given["sections"], json!(["identity", "profiles"]));
    assert!(
        !gave(&site, &entered, account(2), &["identity"]).await,
        "it is answered"
    );
    let (status, refused) = send(&site, &tell, "staff moderate", &Value::Null).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::CONFLICT, &json!("order_silent"))
    );

    // The day comes, and nobody but an owner tells the person.
    sqlx::query("UPDATE moderation.information_orders SET silent_until = 1")
        .execute(&site.pool)
        .await
        .unwrap();
    ws_moderation::clear_contacts_now(&site.state)
        .await
        .unwrap();
    assert!(!knows(&site, person).await);
    // The authority asks for more time, and then lets the hub speak today.
    let today = now(&site).await - 60;
    for until in [day, today, today] {
        let letter = json!({"silent_until": until, "reference": "StA-1 b"});
        let (status, said) = send(&site, &silence, "staff second", &letter).await;
        assert_eq!(
            (status, &said["silence_reference"]),
            (StatusCode::OK, &json!("StA-1 b"))
        );
        assert!(!knows(&site, person).await);
    }
    let (status, told) = send(&site, &tell, "staff second", &Value::Null).await;
    assert_eq!(
        (status, &told["told_by"]),
        (StatusCode::OK, &json!(hex(&SECOND)))
    );
    let events = site.published("data_given", "order_id", "account").await;
    assert_eq!(events, [(id.clone(), person)]);
    let read = own_list(&site, person, "disclosures").await;
    let expected = json!({
        "order_id": id, "order": told["order"], "sections": ["identity", "profiles"],
        "given_at": given["given_at"], "told_at": told["told_at"],
    });
    assert_eq!(read, std::slice::from_ref(&expected));
    let exported = export(&site, person).await;
    assert_eq!(exported, [json!({"kind": "disclosure", "data": expected})]);
    assert!(!knows(&site, account(2)).await);

    let again = send(&site, &tell, "staff moderate", &Value::Null).await;
    assert_eq!(again, (StatusCode::OK, told));
    let letter = json!({"silent_until": day, "reference": "StA-1 c"});
    let (_, refused) = send(&site, &silence, "staff moderate", &letter).await;
    assert_eq!(refused["pointer"], "/silent_until");
    let logged = site.logged().await;
    let logged: Vec<_> = logged
        .iter()
        .map(|(actor, action, _)| (&actor[..], &action[..]))
        .collect();
    assert_eq!(
        logged,
        [
            (&MODERATOR[..], "information_enter"),
            (&MODERATOR[..], "information_answer"),
            (&SECOND[..], "information_silence"),
            (&SECOND[..], "information_silence"),
            (&SECOND[..], "information_tell"),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn an_order_that_gave_something_out_cannot_be_called_none(pool: PgPool) {
    let site = Site::start(pool).await;
    let none = json!({"not_an_order": true});
    let (_, first) = send(&site, "", "staff moderate", &order("StA-1")).await;
    let (_, second) = send(&site, "", "staff moderate", &order("StA-2")).await;
    let path = |order: &Value, act: &str| {
        format!("/{}/{act}", order["order_id"].as_str().unwrap_or_default())
    };
    assert!(gave(&site, &first, account(1), &["identity"]).await);
    for (order, signature) in [(&first, "staff second"), (&second, "staff moderate")] {
        let (status, refused) = send(&site, &path(order, "answer"), signature, &none).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["pointer"], "/not_an_order");
    }
    let (_, forged) = send(&site, &path(&second, "answer"), "staff second", &none).await;
    assert_eq!(forged["not_an_order"], true, "{forged}");
    assert!(!gave(&site, &second, account(1), &["identity"]).await);
    // One that is not answered can still give more out, and the other gave nothing.
    for order in [&first, &second] {
        let (_, refused) = send(&site, &path(order, "tell"), "staff second", &Value::Null).await;
        assert_eq!(refused["code"], "nobody_to_tell", "{refused}");
    }

    let day = now(&site).await;
    let mut other = order("StA-1");
    other["order"]["redress"] = json!("None");
    let (status, refused) = send(&site, "", "staff moderate", &other).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::CONFLICT, &json!("order_entered"))
    );
    for (pointer, value) in [
        ("/order/authority", json!("Two\nlines")),
        ("/order/country", json!("de")),
        ("/order/deadline_at", json!(RECEIVED)),
        ("/order/redress", json!("")),
        ("/order/received_at", json!(day + DAY)),
        ("/silent_until", json!(day + 185 * DAY)),
        ("/silent_until", json!(day - 2 * DAY)),
    ] {
        let mut wrong = order("StA-3");
        wrong["silent_until"] = Value::Null;
        if let Some(member) = wrong.pointer_mut(pointer) {
            *member = value;
        }
        let (_, refused) = send(&site, "", "staff moderate", &wrong).await;
        assert_eq!(refused["pointer"], pointer, "{refused}");
    }
}
