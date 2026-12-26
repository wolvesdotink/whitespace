//! Every route: success, each refusal, unsigned access, other accounts,
//! methods, body limits and cache headers.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_profiles::{BODY_LIMIT_BYTES, NO_STORE, PROFILE_CACHE, PUBLIC_CACHE};

fn body(handle: &str, name: &str, bio: Option<&str>) -> Value {
    json!({"handle": handle, "display_name": name, "bio": bio})
}

#[sqlx::test(migrations = false)]
async fn the_first_put_creates_the_profile_and_every_read_finds_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let reply = site
        .put(
            quill,
            &body("Quill.Fern", " Quill Fern ", Some("Grows\r\nmoss.")),
        )
        .await;
    let own = reply.assert_status(StatusCode::CREATED).clone();
    assert_eq!(reply.header("location"), Some("/profiles/quill.fern"));
    assert_eq!(reply.header("cache-control"), Some(NO_STORE));
    assert_eq!(
        own,
        json!({
            "account": hex(quill.as_bytes()),
            "handle": "quill.fern",
            "display_name": "Quill Fern",
            "bio": "Grows\nmoss.",
            "created_at": T0,
            "updated_at": T0,
            "next_handle_change_at": null,
            "held_handles": [],
            "removed_fields": [],
        })
    );
    assert_no_count_keys(&own);

    let public = json!({
        "account": hex(quill.as_bytes()),
        "handle": "quill.fern",
        "display_name": "Quill Fern",
        "bio": "Grows\nmoss.",
        "created_at": T0,
    });
    for path in [
        "/profiles/quill.fern".to_owned(),
        "/profiles/QUILL.FERN".to_owned(),
        "/profiles/Quill.Fern".to_owned(),
        format!("/profiles/by-account/{}", hex(quill.as_bytes())),
    ] {
        let reply = site.get(&path).await;
        assert_eq!(reply.assert_status(StatusCode::OK), &public, "{path}");
        assert_eq!(reply.header("cache-control"), Some(PROFILE_CACHE), "{path}");
        assert_no_count_keys(&reply.body);
    }

    let reply = site.own(quill).await;
    assert_eq!(reply.assert_status(StatusCode::OK), &own);
    assert_eq!(reply.header("cache-control"), Some(NO_STORE));
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_later_put_changes_the_members_it_holds(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put(quill, &body("quill.fern", "Quill", Some("Old bio.")))
        .await
        .assert_status(StatusCode::CREATED);

    site.clock.advance(60);
    let reply = site
        .put(quill, &body("quill.fern", "Quill Fern", None))
        .await;
    let own = reply.assert_status(StatusCode::OK);
    assert_eq!(reply.header("location"), None);
    assert_eq!(own["display_name"], "Quill Fern");
    assert_eq!(own["bio"], Value::Null, "a null bio removes the bio");
    assert_eq!(own["created_at"], T0);
    assert_eq!(own["updated_at"], T0 + 60);

    // The same profile again changes nothing, not even the time.
    site.clock.advance(60);
    let reply = site
        .put(
            quill,
            &json!({"handle": "Quill.Fern", "display_name": " Quill Fern"}),
        )
        .await;
    assert_eq!(reply.assert_status(StatusCode::OK)["updated_at"], T0 + 60);
    // A member that is left out stays as it is.
    site.put(quill, &json!({"bio": "New bio."}))
        .await
        .assert_status(StatusCode::OK);
    let reply = site.put(quill, &json!({"display_name": "Fern"})).await;
    let own = reply.assert_status(StatusCode::OK);
    assert_eq!(
        (&own["handle"], &own["display_name"], &own["bio"]),
        (&json!("quill.fern"), &json!("Fern"), &json!("New bio."))
    );
    // An empty bio is no bio.
    let reply = site
        .put(quill, &body("quill.fern", "Quill Fern", Some("  \n ")))
        .await;
    assert_eq!(reply.assert_status(StatusCode::OK)["bio"], Value::Null);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn every_field_refusal_names_its_code_and_field(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let long_bio = "a".repeat(301);
    let cases: Vec<(Value, StatusCode, &str, &str)> = vec![
        (
            body("ab", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_short",
            "/handle",
        ),
        (
            body(&"a".repeat(31), "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
            "/handle",
        ),
        (
            body("qu ill", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_characters",
            "/handle",
        ),
        (
            body("qüill", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_characters",
            "/handle",
        ),
        (
            body("_quill", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_format",
            "/handle",
        ),
        (
            body("qu..ill", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_format",
            "/handle",
        ),
        (
            body("admin", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "handle_reserved",
            "/handle",
        ),
        (
            body("Settings", "Q", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "handle_reserved",
            "/handle",
        ),
        (
            body("quill", " ", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_short",
            "/display_name",
        ),
        (
            body("quill", &"q".repeat(61), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
            "/display_name",
        ),
        (
            body("quill", "Q\nF", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_characters",
            "/display_name",
        ),
        (
            body("quill", "Q\u{202E}F", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_characters",
            "/display_name",
        ),
        (
            body("quill", &format!("x{}", "\u{0316}".repeat(16)), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "cluster_too_long",
            "/display_name",
        ),
        (
            body("quill", "Q", Some(&long_bio)),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
            "/bio",
        ),
        (
            body("quill", "Q", Some("1\n2\n3\n4\n5\n6\n7")),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_many_line_breaks",
            "/bio",
        ),
        (
            body("quill", "Q", Some("a\tb")),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_characters",
            "/bio",
        ),
        (
            json!({"handle": "quill", "display_name": "Q", "links": ["http://example.org"]}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_format",
            "/links",
        ),
        (
            json!({"handle": "quill", "display_name": "Q", "title": "a".repeat(61)}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
            "/title",
        ),
        (
            json!({"handle": "quill", "display_name": "Q", "legal_notice": "a".repeat(901)}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
            "/legal_notice",
        ),
        // The first field at fault decides.
        (
            body("ab", "", Some("a\tb")),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_short",
            "/handle",
        ),
    ];
    for (input, status, code, pointer) in cases {
        let reply = site.put(quill, &input).await;
        reply.assert_refused(status, code, Some(pointer));
        assert_eq!(reply.header("cache-control"), Some(NO_STORE));
    }
    site.own(quill)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    assert!(site.handle_rows().await.is_empty());
    assert!(site.all_events().await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn bodies_that_do_not_parse_are_malformed(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let other = account(2);
    for raw in [
        "".to_owned(),
        "not json".to_owned(),
        "[]".to_owned(),
        r#"{"handle": "quill"}"#.to_owned(),
        r#"{"display_name": "Q"}"#.to_owned(),
        r#"{"handle": 7, "display_name": "Q"}"#.to_owned(),
        r#"{"handle": null, "display_name": "Q"}"#.to_owned(),
        r#"{"handle": "quill", "display_name": "Q", "bio": 3}"#.to_owned(),
        // The account never comes from the body.
        format!(
            r#"{{"handle": "quill", "display_name": "Q", "account": "{}"}}"#,
            hex(other.as_bytes())
        ),
        r#"{"handle": "quill", "display_name": "Q", "follower_count": 9}"#.to_owned(),
    ] {
        let reply = site.send(put_request(quill, &raw)).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed", None);
    }
    assert!(site.handle_rows().await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_handle_in_use_is_taken_in_any_case(pool: PgPool) {
    let site = Site::start(pool).await;
    site.put_handle(account(1), "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    for handle in ["quill.fern", "QUILL.FERN", "Quill.Fern"] {
        site.put_handle(account(2), handle).await.assert_refused(
            StatusCode::CONFLICT,
            "handle_taken",
            Some("/handle"),
        );
    }
    // The owner keeps it, in any case.
    site.put_handle(account(1), "QUILL.fern")
        .await
        .assert_status(StatusCode::OK);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn signed_routes_refuse_unsigned_requests(pool: PgPool) {
    let site = Site::start(pool).await;
    site.put_handle(account(1), "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    let payload = body("moss.lark", "Moss", None).to_string();
    for (method, request_body) in [
        ("PUT", payload.clone()),
        ("GET", String::new()),
        ("DELETE", String::new()),
    ] {
        for header in [None, Some("test zz"), Some("")] {
            let mut builder = Request::builder().method(method).uri("/profiles/me");
            if let Some(header) = header {
                builder = builder.header("whitespace-signature", header);
            }
            let request = builder
                .body(Body::from(request_body.clone()))
                .unwrap_or_else(|err| panic!("{err}"));
            let reply = site.send(request).await;
            assert_eq!(
                reply.status,
                StatusCode::UNAUTHORIZED,
                "{method} {header:?}"
            );
            assert_eq!(
                reply.header("www-authenticate"),
                Some("Whitespace-Signature")
            );
        }
    }
    assert_eq!(site.handle_rows().await.len(), 1);
    site.get("/profiles/quill.fern")
        .await
        .assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_caller_changes_only_its_own_profile(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let moss = account(2);
    site.put_handle(quill, "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    let before = site.get("/profiles/quill.fern").await.body;

    // Moss's signature acts for moss, whatever the body says.
    let reply = site.put(moss, &body("moss.lark", "Quill Fern", None)).await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["account"],
        hex(moss.as_bytes())
    );
    assert_eq!(site.get("/profiles/quill.fern").await.body, before);

    // Moss's own read and delete act on moss's profile only.
    assert_eq!(site.own(moss).await.body["handle"], "moss.lark");
    site.delete(moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.get("/profiles/quill.fern").await.body, before);
    site.delete(moss)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);

    // There is no route that names another account for a write.
    for method in ["PUT", "DELETE", "POST", "PATCH"] {
        let request = signed(
            method,
            "/profiles/quill.fern",
            moss,
            Body::from(body("quill.fern", "Moss", None).to_string()),
        );
        let reply = site.send(request).await;
        assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
        let request = signed(
            method,
            &format!("/profiles/by-account/{}", hex(quill.as_bytes())),
            moss,
            Body::empty(),
        );
        assert_eq!(
            site.send(request).await.status,
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
    assert_eq!(site.get("/profiles/quill.fern").await.body, before);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn methods_other_than_the_documented_ones_are_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    for (method, path, allow) in [
        ("POST", "/profiles/me", "GET,HEAD,PUT,DELETE"),
        ("PATCH", "/profiles/me", "GET,HEAD,PUT,DELETE"),
        ("POST", "/profiles/quill.fern", "GET,HEAD"),
        ("PUT", "/profiles/by-account/00", "GET,HEAD"),
    ] {
        let reply = site
            .send(signed(method, path, account(1), Body::from("{}")))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path}"
        );
        let mut got: Vec<&str> = reply
            .header("allow")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .collect();
        let mut want: Vec<&str> = allow.split(',').collect();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want, "{method} {path}");
    }
}

/// A profile body of `len` bytes: valid JSON, padded with spaces.
fn padded(len: usize) -> String {
    let core = r#"{"handle": "quill.fern", "display_name": "Quill"}"#;
    format!("{}{core}", " ".repeat(len - core.len()))
}

#[sqlx::test(migrations = false)]
async fn the_body_limit_applies_to_profile_writes(pool: PgPool) {
    let site = Site::start(pool).await;
    let reply = site
        .send(put_request(account(1), &padded(BODY_LIMIT_BYTES + 1)))
        .await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(site.handle_rows().await.is_empty());

    let reply = site
        .send(put_request(account(1), &padded(BODY_LIMIT_BYTES)))
        .await;
    reply.assert_status(StatusCode::CREATED);
}

/// `text` with every character written as a JSON `\u` escape.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    let mut units = [0u16; 2];
    for c in text.chars() {
        for unit in c.encode_utf16(&mut units) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out
}

#[sqlx::test(migrations = false)]
async fn the_largest_valid_profile_fits_the_limit_in_any_escaping(pool: PgPool) {
    let site = Site::start(pool).await;
    // A cluster of 16 code points outside the BMP, in NFC: OLD ITALIC
    // LETTER A and 15 musical combining marks, sorted by their combining
    // class. Each takes 12 bytes as escapes.
    let cluster: String = std::iter::once('\u{10300}')
        .chain('\u{1D17B}'..='\u{1D182}')
        .chain('\u{1D18A}'..='\u{1D18B}')
        .chain('\u{1D185}'..='\u{1D189}')
        .collect();
    assert_eq!(cluster.chars().count(), 16);
    let name = cluster.repeat(60);
    let bio = cluster.repeat(300);
    let notice = cluster.repeat(900);
    let raw = format!(
        r#"{{"handle":"{}","display_name":"{}","title":"{}","bio":"{}","legal_notice":"{}"}}"#,
        escaped("abcdefghijklmnopqrstuvwxyz0123"),
        escaped(&name),
        escaped(&name),
        escaped(&bio),
        escaped(&notice)
    );
    assert!(raw.len() <= BODY_LIMIT_BYTES, "{} bytes", raw.len());
    let reply = site.send(put_request(account(1), &raw)).await;
    let own = reply.assert_status(StatusCode::CREATED);
    assert_eq!(own["display_name"], name);
    assert_eq!(own["bio"], bio);
    assert_eq!(own["legal_notice"], notice);
}

#[sqlx::test(migrations = false)]
async fn reads_of_missing_profiles(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.own(quill)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    site.delete(quill)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    let reply = site
        .get(&format!("/profiles/by-account/{}", hex(quill.as_bytes())))
        .await;
    reply.assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    assert_eq!(reply.header("cache-control"), Some(PUBLIC_CACHE));
    for bad in [
        "00".to_owned(),
        "AB".repeat(16),
        "zz".repeat(16),
        "ab".repeat(17),
        // Not UTF-8 once the percent escapes are decoded: refused like
        // any other malformed id, not by the path extractor.
        "%FF".to_owned(),
        "%C3%28".to_owned(),
        format!("{}%FF", "ab".repeat(16)),
        format!("{}%FF", "a".repeat(30)),
    ] {
        let reply = site.get(&format!("/profiles/by-account/{bad}")).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed", None);
        assert_eq!(reply.header("cache-control"), Some(PUBLIC_CACHE));
    }
}

#[sqlx::test(migrations = false)]
async fn delete_removes_the_profile_from_every_read(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    let reply = site.delete(quill).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(reply.header("cache-control"), Some(NO_STORE));
    site.own(quill)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    site.get("/profiles/quill.fern").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
    site.get(&format!("/profiles/by-account/{}", hex(quill.as_bytes())))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    // The handle stays, held for the account.
    assert_eq!(
        site.handle_rows().await,
        [(
            "quill.fern".to_owned(),
            hex(quill.as_bytes()),
            Some(i64::try_from(T0 + 30 * DAY).unwrap_or_default())
        )]
    );
    site.assert_consistent().await;
}

/// The parts of a public answer a client can see: status, body and every
/// header.
async fn public_answer(site: &Site, path: &str) -> (StatusCode, Value, Vec<(String, String)>) {
    let reply = site.get(path).await;
    let mut headers: Vec<(String, String)> = reply
        .headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                value.to_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    headers.sort();
    (reply.status, reply.body, headers)
}

#[sqlx::test(migrations = false)]
async fn a_held_handle_reads_exactly_like_one_never_used(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let moss = account(2);
    site.put_handle(quill, "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "new.quill")
        .await
        .assert_status(StatusCode::OK);
    site.put_handle(moss, "gone.moss")
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(moss)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let never = public_answer(&site, "/profiles/never.used").await;
    assert_eq!(never.0, StatusCode::NOT_FOUND);
    assert_eq!(never.1["code"], "profile_not_found");
    for (name, value) in [
        ("cache-control", PUBLIC_CACHE),
        ("content-type", "application/problem+json"),
    ] {
        assert!(
            never.2.contains(&(name.to_owned(), value.to_owned())),
            "{:?}",
            never.2
        );
    }
    for path in [
        "/profiles/old.quill",
        "/profiles/OLD.QUILL",
        "/profiles/gone.moss",
        "/profiles/admin",
        "/profiles/x",
        "/profiles/not%20a%20handle",
        "/profiles/%C3%BC%C3%BC%C3%BC",
        // Not UTF-8 once the percent escapes are decoded.
        "/profiles/%FF",
        "/profiles/%C3%28",
        &format!("/profiles/{}%FF", "a".repeat(30)),
    ] {
        assert_eq!(public_answer(&site, path).await, never, "{path}");
    }
    site.get("/profiles/new.quill")
        .await
        .assert_status(StatusCode::OK);
}
