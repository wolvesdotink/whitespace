//! The transparency numbers in the complete application: they stay when the
//! accounts go, and each role reads and publishes what the plan gives it.

use crate::common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, publish, review, send};
use common::reports::{Site, text};
use common::staff::staff_call;
use serde_json::json;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};

const INTO_2024: &str = "
    UPDATE moderation.reports SET received_at = 1719792000;
    UPDATE comments.review_counts SET year = 2024, first_day = '2024-03-01';";

#[sqlx::test(migrations = false)]
async fn the_numbers_outlive_the_accounts_and_an_owner_publishes_them(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let post = publish(&site.setup, &site.owner, "A forest path.").await;
    let envelope = comment(&site.reporter, &post, "Where is this?");
    send(&site.setup, &site.reporter, &envelope).await;
    assert_eq!(review(&site.setup).await.decided, 1);
    site.report_of(&site.reporter, json!({ "post_id": post }))
        .await;
    sqlx::raw_sql(INTO_2024)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let path = "/moderation/transparency/2024";
    let before = site.staff("GET", path, None).await;
    let exact = &before["exact"];
    assert_eq!(
        exact["reports"]["kinds"],
        json!({"guideline_harassment": 1})
    );
    assert_eq!(exact["reviewer"]["kinds"], json!({"published": 1}));
    assert_eq!(exact["reviewer_counted_from"], "2024-03-01");
    // The first ended before the hub counted, the second has not begun.
    for uncounted in ["2023", "2999"] {
        let path = format!("/moderation/transparency/{uncounted}");
        let (status, _) = site.try_staff("GET", &path, None).await;
        assert_eq!(status.as_u16(), 404, "{uncounted}");
    }
    for gone in [&site.owner, &site.reporter] {
        site.delete_account(gone).await;
    }
    site.run_outbox().await;
    assert_eq!(site.staff("GET", path, None).await, before);

    for (role, read) in [("auditor", 200), ("moderator", 403)] {
        let key = SigningKey::generate(SignatureAlgorithm::MlDsa65);
        let key = key.unwrap_or_else(|err| panic!("{err}"));
        let public = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
        let body = json!({"key": public, "roles": [role]});
        let member = site.staff("POST", "/staff/members", Some(body)).await;
        let id = text(&member["staff"]);
        for (method, expected) in [("GET", read), ("POST", 403)] {
            let (status, _) = staff_call(&site.setup, (&key, &id), method, path, None).await;
            assert_eq!(status.as_u16(), expected, "{role} {method}");
        }
    }

    let published = site.staff("POST", path, None).await;
    let everybody = common::get("/moderation/transparency");
    let everybody = site.setup.send(everybody).await.json();
    assert_eq!(everybody, json!({ "years": [published] }));
    let entry = &site.staff("GET", "/staff/log", None).await["entries"][0];
    assert_eq!(
        (&entry["action"], &entry["resource"]),
        (&json!("transparency_publish"), &json!("2024"))
    );
}
