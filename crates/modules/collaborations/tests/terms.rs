//! The terms of a request and the signatures under them, over HTTP.

mod common;

use std::sync::atomic::Ordering::SeqCst;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::table::{DAY, ORGANISATION, START, TODAY, Table, envelope, numbers, terms_of, version};
use common::{TestBlockCheck, TestStanding, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::RequestRecords;
use ws_core::{
    CollaborationRequests, ProjectFounder, ReportedRequest, RequestTermsWords, RequestWords,
};
use ws_protocol::terms::{Part, PartKind, Side, Terms, TermsFields};

#[sqlx::test(migrations = false)]
async fn a_version_holds_the_words_of_its_writer_for_both_sides(pool: PgPool) {
    let table = Table::start(pool).await;
    let nothing = json!({ "side": "first", "holds": null, "project": null,
        "organisations": [], "versions": [] });
    assert_eq!(table.read(1).await.body, nothing);
    let written = table.write(1, version(1)).await;
    let body = written.assert_status(StatusCode::CREATED);
    assert_eq!(written.header("cache-control"), Some("no-store"));
    let expected = TermsFields {
        request: ws_core::parse_hex(table.id.as_bytes()).unwrap(),
        number: 1,
        sides: [account(1), account(2)],
        owner: Side::Second,
        answer_days: 7,
        change_rounds: 2,
        public_days: 90,
        shares_figures: true,
        title: "Spring 1".to_owned(),
        agreed: "Name the studio.".to_owned(),
        parts: vec![Part {
            kind: PartKind::Story,
            by: Side::First,
            last_day: TODAY,
            shows: "The door.".to_owned(),
            price: None,
        }],
        payment: None,
        extensions: Vec::new(),
    };
    assert_eq!(terms_of(body, 1).fields(), &expected);
    let version_one = &body["versions"][0];
    assert_eq!(version_one["written_by"], "first");
    assert_eq!(version_one["note"], "Note 1");
    // A retry finds it, and the other side reads the same.
    let again = table.write(1, version(1)).await;
    assert_eq!(again.assert_status(StatusCode::OK), body);
    let mut theirs = body.clone();
    theirs["side"] = json!("second");
    assert_eq!(table.read(2).await.body, theirs);
}

#[sqlx::test(migrations = false)]
async fn a_version_holds_once_both_sides_signed_it_until_they_sign_a_newer_one(pool: PgPool) {
    let table = Table::start(pool).await;
    let written = table.write(1, version(1)).await.body;
    let envelope = envelope((2, 2), Side::Second, START, terms_of(&written, 1));
    let signed = table.send(2, 1, &envelope).await;
    let body = signed.assert_status(StatusCode::OK);
    assert_eq!(body["holds"], json!(null));
    let signature = json!({ "side": "second", "account": hex(account(2).as_bytes()),
        "signature": envelope, "received_at": START });
    assert_eq!(body["versions"][0]["signatures"], json!([signature]));
    // A repeat changes nothing, later neither.
    table.keys.clock.store(START + 5, SeqCst);
    assert_eq!(table.sign(2, 1).await, signed);

    // A new version keeps the other side from signing this one.
    table.write(1, version(2)).await;
    let late = table.sign(1, 1).await;
    late.assert_refused(StatusCode::CONFLICT, "terms_changed");
    table.sign(2, 1).await.assert_status(StatusCode::OK);
    table.sign(1, 2).await.assert_status(StatusCode::OK);
    let agreed = table.sign(2, 2).await;
    assert_eq!(agreed.assert_status(StatusCode::OK)["holds"], 2);

    for (writer, number, shown) in [(2, 3, vec![3, 2]), (1, 4, vec![4, 3, 2])] {
        let written = table.write(writer, version(number)).await;
        let body = written.assert_status(StatusCode::CREATED);
        assert_eq!((&body["holds"], numbers(body)), (&json!(2), shown));
    }
    table.sign(1, 4).await;
    let body = table.sign(2, 4).await.body;
    assert_eq!((&body["holds"], numbers(&body)), (&json!(4), vec![4, 3]));
}

#[sqlx::test(migrations = false)]
async fn the_other_side_is_told_once_of_a_version_and_of_a_signature(pool: PgPool) {
    let table = Table::start(pool).await;
    for status in [StatusCode::CREATED, StatusCode::OK] {
        table.write(1, version(1)).await.assert_status(status);
    }
    for who in [2, 2, 1] {
        table.sign(who, 1).await.assert_status(StatusCode::OK);
    }
    let told = [
        (2, "requested"),
        (1, "accepted"),
        (2, "written"),
        (1, "signed"),
        (2, "signed"),
    ];
    let told = told.map(|(who, change)| (account(who), change.to_owned()));
    assert_eq!(table.site.told(&table.id).await, told);
}

#[sqlx::test(migrations = false)]
async fn the_first_terms_that_hold_make_the_project(pool: PgPool) {
    let table = Table::start(pool).await;
    table.write(1, version(1)).await;
    let once = table.sign(1, 1).await;
    assert_eq!(once.assert_status(StatusCode::OK)["project"], json!(null));
    assert_eq!(table.projects.made(), []);
    let agreed = table.sign(2, 1).await;
    let project = agreed.assert_status(StatusCode::OK)["project"].clone();
    assert_eq!(project, "1".repeat(32));
    let person = |seed| ProjectFounder {
        account: account(seed),
        is_organisation: false,
    };
    // The terms name the second side as the owner.
    let made = [("Spring 1".to_owned(), person(2), person(1))];
    assert_eq!(table.projects.made(), made);

    // The project has its owner now, and newer terms make no other.
    let mut other_owner = version(2);
    other_owner["owner"] = json!("first");
    let refused = table.write(1, other_owner).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
    table.agree(2).await;
    let body = table.read(1).await.body;
    assert_eq!((&body["holds"], &body["project"]), (&json!(2), &project));
    assert_eq!(table.projects.made(), made);
}

#[sqlx::test(migrations = false)]
async fn a_new_version_follows_the_newest_one(pool: PgPool) {
    let table = Table::start(pool).await;
    let changed = (StatusCode::CONFLICT, "terms_changed");
    let early = table.write(1, version(2)).await;
    early.assert_refused(changed.0, changed.1);
    table.write(1, version(1)).await;
    let mut other_note = version(1);
    other_note["note"] = json!("Another note");
    let mut other_words = version(1);
    other_words["answer_days"] = json!(8);
    for (who, body) in [
        (1, other_note),
        (1, other_words),
        // The same words, but of the other side.
        (2, version(1)),
        (2, version(3)),
    ] {
        let refused = table.write(who, body).await;
        refused.assert_refused(changed.0, changed.1);
    }
    let many = "INSERT INTO collaborations.terms (request, number, side, note, terms)
        SELECT request, n, side, note, terms FROM collaborations.terms, generate_series(2, 99) n";
    table.site.run(&[many]).await;
    let last = table.write(2, version(100)).await;
    last.assert_status(StatusCode::CREATED);
    let more = table.write(2, version(101)).await;
    more.assert_refused(StatusCode::CONFLICT, "version_limit_reached");
}

#[sqlx::test(migrations = false)]
async fn of_two_versions_written_at_once_one_is_the_next(pool: PgPool) {
    let table = Table::start(pool).await;
    let mut held = table.site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM collaborations.requests FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let at_once = async { tokio::join!(table.write(1, version(1)), table.write(2, version(1))) };
    let release = async {
        table.site.until_waiting(2).await;
        held.commit().await.unwrap();
    };
    let ((one, other), ()) = tokio::join!(at_once, release);
    let mut statuses = [one.status, other.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);
}

#[sqlx::test(migrations = false)]
async fn terms_say_something_and_have_an_end(pool: PgPool) {
    let table = Table::start(pool).await;
    // Characters of 4 bytes, and of 8 that count as one.
    let (long, flags) = (|n| "\u{1f600}".repeat(n), "\u{1f1e9}\u{1f1ea}".repeat(500));
    let parts = |shows: &str, count: usize| {
        let part = json!({ "kind": "post", "by": "second", "last_day": TODAY, "shows": shows });
        Value::Array(vec![part; count])
    };
    let cases = [
        ("number", json!(0), "invalid_terms"),
        ("owner", json!("third"), "malformed"),
        ("answer_days", json!(2), "invalid_terms"),
        ("answer_days", json!(15), "invalid_terms"),
        ("change_rounds", json!(6), "invalid_terms"),
        ("public_days", json!(366), "invalid_terms"),
        ("title", json!(" "), "invalid_title"),
        ("title", json!(long(61)), "invalid_title"),
        ("agreed", json!(long(2001)), "invalid_terms"),
        ("agreed", json!("a\u{0}b"), "invalid_terms"),
        ("parts", json!([]), "invalid_terms"),
        ("parts", parts("A door", 11), "invalid_terms"),
        ("parts", parts(" ", 1), "invalid_terms"),
        ("parts", parts(&long(501), 1), "invalid_terms"),
        // Each text is short enough, and all of them are not.
        ("parts", parts(&flags, 10), "invalid_terms"),
        ("note", json!(long(501)), "invalid_note"),
    ];
    for (field, value, code) in cases {
        let mut body = version(1);
        body[field] = value;
        let refused = table.write(1, body).await;
        assert_eq!(refused.body["code"], code, "{field}");
        refused.assert_refused(StatusCode::BAD_REQUEST, code);
    }
    let mut longest = version(1);
    longest["title"] = json!(long(60));
    longest["agreed"] = json!(long(2000));
    longest["parts"] = parts(&long(500), 10);
    longest["note"] = json!(long(500));
    let written = table.write(1, longest).await;
    written.assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn a_last_day_is_ahead_unless_it_was_agreed(pool: PgPool) {
    let table = Table::start(pool).await;
    let part = |last_day: u32, shows: &str| json!({ "kind": "post", "by": "second", "last_day": last_day, "shows": shows });
    let with = |number: u32, parts: Value| {
        let mut body = version(number);
        body["parts"] = parts;
        body
    };
    let passed = (StatusCode::UNPROCESSABLE_ENTITY, "last_day_passed");
    let refused = table.write(1, with(1, json!([part(TODAY - 1, "A")]))).await;
    refused.assert_refused(passed.0, passed.1);
    let far = with(1, json!([part(TODAY + 367, "A")]));
    let refused = table.write(1, far).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
    let ends = json!([part(TODAY, "A"), part(TODAY + 366, "B")]);
    table.write(1, with(1, ends)).await;
    for who in [1, 2] {
        table.sign(who, 1).await.assert_status(StatusCode::OK);
    }

    table.keys.clock.store(START + DAY, SeqCst);
    let refused = table.write(2, with(2, json!([part(TODAY, "Other")]))).await;
    refused.assert_refused(passed.0, passed.1);
    let kept = json!([part(TODAY, "A"), part(TODAY + 1, "C")]);
    let written = table.write(2, with(2, kept)).await;
    written.assert_status(StatusCode::CREATED);
    table.sign(2, 2).await.assert_status(StatusCode::OK);
    // The day of the other part passes before the second signature.
    table.keys.clock.store(START + 2 * DAY, SeqCst);
    let refused = table.sign(1, 2).await;
    refused.assert_refused(passed.0, passed.1);
}

#[sqlx::test(migrations = false)]
async fn only_a_signature_of_the_side_under_these_words_counts(pool: PgPool) {
    let table = Table::start(pool).await;
    let written = table.write(1, version(1)).await.body;
    let terms = || terms_of(&written, 1);
    let mut other = terms().fields().clone();
    other.agreed = "Something else.".to_owned();
    let other = Terms::new(other).unwrap();
    let good = envelope((1, 1), Side::First, START, terms());
    let mut forged = URL_SAFE_NO_PAD.decode(&good).unwrap();
    *forged.last_mut().unwrap() ^= 1;
    let (first, second) = (Side::First, Side::Second);
    let made = [
        // The key of another person, one the hub does not know, and the name
        // of another person under the caller's own key.
        ((1, 2), first, START, terms(), "wrong_signer"),
        ((1, 9), first, START, terms(), "wrong_signer"),
        ((2, 1), first, START, terms(), "wrong_account"),
        ((1, 1), second, START, terms(), "terms_mismatch"),
        ((1, 1), first, START, other, "terms_mismatch"),
        ((1, 1), first, START + 301, terms(), "not_yet_valid"),
    ]
    .map(|(who, side, at, terms, code)| (envelope(who, side, at, terms), code));
    let others = [
        (URL_SAFE_NO_PAD.encode(&forged), "bad_signature"),
        ("no envelope".to_owned(), "malformed"),
    ];
    for (envelope, code) in made.into_iter().chain(others) {
        let status = match code {
            "wrong_signer" | "wrong_account" | "bad_signature" => StatusCode::FORBIDDEN,
            "malformed" => StatusCode::BAD_REQUEST,
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        let refused = table.send(1, 1, &envelope).await;
        refused.assert_refused(status, code);
    }
    // No version has this number.
    let refused = table.send(1, 2, &good).await;
    refused.assert_refused(StatusCode::CONFLICT, "terms_changed");
    table.keys.is_suspended.store(true, SeqCst);
    let refused = table.send(1, 1, &good).await;
    refused.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
    table.keys.is_suspended.store(false, SeqCst);
    table.keys.revoked_at.store(START, SeqCst);
    let refused = table.send(1, 1, &good).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(table.read(1).await.body, written);
}

#[sqlx::test(migrations = false)]
async fn terms_belong_to_the_two_sides_of_an_accepted_request(pool: PgPool) {
    let mut table = Table::start(pool).await;
    let written = table.write(1, version(1)).await.body;
    let signature = envelope((3, 3), Side::First, START, terms_of(&written, 1));
    let open = table.site.requested(3, 4, 1).await;
    for _ in 0..2 {
        for reply in [
            table.read(3).await,
            table.write(3, version(1)).await,
            table.send(3, 1, &signature).await,
        ] {
            reply.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
        }
        // Then the sender of a request that nobody accepted yet.
        table.id.clone_from(&open);
    }
}

#[sqlx::test(migrations = false)]
async fn a_block_or_a_closing_ends_what_the_two_agree_on_and_no_reading(pool: PgPool) {
    let table = Table::start(pool).await;
    let (pool, one, two) = (&table.site.pool, account(1), account(2));
    let written = table.write(1, version(1)).await.body;
    for case in ["blocks", "blocked", "closed"] {
        match case {
            "blocks" => TestBlockCheck::block(pool, one, two).await,
            "blocked" => TestBlockCheck::block(pool, two, one).await,
            _ => TestStanding::close(pool, two).await,
        }
        let refused = table.write(1, version(2)).await;
        refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
        assert_eq!(table.sign(1, 1).await, refused, "{case}");
        assert_eq!(table.read(1).await.body, written, "{case}");
        TestBlockCheck::unblock(pool).await;
    }
}

#[sqlx::test(migrations = false)]
async fn an_admin_signs_for_the_organisation(pool: PgPool) {
    let mut table = Table::start(pool).await;
    table.site.person(ORGANISATION).await;
    let organisation = format!("?organisation={}", hex(account(ORGANISATION).as_bytes()));
    let everyone = json!({"requests_from": "everyone"});
    let setting = format!("/requests-from{organisation}");
    let set = table.site.tell("PUT", account(3), &setting, everyone).await;
    set.assert_status(StatusCode::NO_CONTENT);
    table.page.0.store(true, SeqCst);
    table.id = table.site.requested(1, ORGANISATION, 2).await;
    let accept = format!("/requests/{}/accept{organisation}", table.id);
    let accepted = table.site.ask("POST", account(3), &accept).await;
    accepted.assert_status(StatusCode::NO_CONTENT);
    table.page.0.store(false, SeqCst);
    let send = async |who: u8, query: &str, number: u32| {
        let terms = terms_of(&table.read(1).await.body, number);
        let signature = envelope((3, 3), Side::Second, START, terms);
        let path = format!("/requests/{}/signatures{query}", table.id);
        let body = json!({ "number": number, "signature": signature });
        table.site.tell("POST", account(who), &path, body).await
    };
    table.write(1, version(1)).await;
    for (who, query, code) in [
        (3, "", "request_not_found"),
        (4, organisation.as_str(), "organisation_not_found"),
    ] {
        let refused = send(who, query, 1).await;
        refused.assert_refused(StatusCode::NOT_FOUND, code);
    }
    let signed = send(3, &organisation, 1).await;
    let body = signed.assert_status(StatusCode::OK);
    assert_eq!(body["side"], "second");
    assert_eq!(body["organisations"], json!(["second"]));
    // The record names the person who signed.
    let signatures = &body["versions"][0]["signatures"];
    assert_eq!(signatures[0]["account"], hex(account(3).as_bytes()));

    // Its page is not public, so it can own no project yet.
    let refused = table.sign(1, 1).await;
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
    table.write(1, version(2)).await;
    table.sign(1, 2).await.assert_status(StatusCode::OK);
    let refused = send(3, &organisation, 2).await;
    refused.assert_refused(StatusCode::CONFLICT, "page_not_public");
    table.page.0.store(true, SeqCst);
    let agreed = send(3, &organisation, 2).await;
    assert_eq!(agreed.assert_status(StatusCode::OK)["holds"], 2);
    let (_, owner, other) = table.projects.made().remove(0);
    assert_eq!(owner.account, account(ORGANISATION));
    assert!(owner.is_organisation && !other.is_organisation);
}

#[sqlx::test(migrations = false)]
async fn what_both_signed_stays_until_both_accounts_are_gone(pool: PgPool) {
    let table = Table::start(pool).await;
    let without_terms = table.site.requested(1, 3, 2).await;
    let accepted = table.site.answer(3, &without_terms, "accept").await;
    accepted.assert_status(StatusCode::NO_CONTENT);
    table.agree(1).await;
    table.site.attach_figures().await;
    let mut kept = table.read(2).await.body;
    kept["versions"][0]["note"] = json!("");
    table.write(2, version(2)).await;
    let received = async |who: u8| {
        let list = table.site.ask("GET", account(who), "/requests/received");
        list.await.body["requests"].clone()
    };
    TestStanding::delete(&table.site.pool, account(1)).await;
    // At once, and after the handler ran.
    for _ in 0..2 {
        let requests = received(2).await;
        let request = &requests[0];
        assert_eq!(request["id"], table.id);
        assert_eq!(request.get("account"), None);
        assert_eq!(
            (&request["title"], &request["brief"]),
            (&json!(""), &json!(""))
        );
        assert_eq!(request.get("figures"), None);
        assert_eq!(received(3).await, json!([]));
        assert_eq!(table.read(2).await.body, kept);
        let refused = table.write(2, version(2)).await;
        refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
        table.site.run_outbox().await;
    }
    for (rows, count) in [
        (
            "SELECT count(*) FROM collaborations.requests
             WHERE title = '' AND figures IS NULL",
            1,
        ),
        ("SELECT count(*) FROM collaborations.requests", 1),
        (
            "SELECT count(*) FROM collaborations.terms WHERE note = ''",
            1,
        ),
        ("SELECT count(*) FROM collaborations.terms", 1),
    ] {
        assert_eq!(table.site.count(rows).await, count, "{rows}");
    }
    table.site.erase(2).await;
    for rows in [
        "SELECT count(*) FROM collaborations.requests",
        "SELECT count(*) FROM collaborations.signatures",
    ] {
        assert_eq!(table.site.count(rows).await, 0, "{rows}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_removal_leaves_what_both_signed_whole_and_ends_the_rest(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree(1).await;
    let signed = table.read(1).await.body["versions"][0].clone();
    table.write(2, version(2)).await;
    table.sign(2, 2).await.assert_status(StatusCode::OK);
    let before = table.read(1).await.body;
    let key = ws_core::parse_hex(table.id.as_bytes()).unwrap();
    let mut conn = table.site.pool.acquire().await.unwrap();
    let withheld = RequestRecords
        .withhold_request(&mut conn, &key, [1; 16])
        .await;
    assert!(withheld.unwrap());

    // The bytes and both signatures stay, the note that nobody signed goes.
    let mut kept = signed;
    kept["note"] = json!("");
    for (who, side) in [(1, "first"), (2, "second")] {
        let body = table.read(who).await.body;
        let expected = json!({ "side": side, "holds": 1, "project": before["project"],
            "organisations": [], "removed": true, "versions": [kept] });
        assert_eq!(body, expected);
        let refused = table.write(who, version(3)).await;
        refused.assert_refused(StatusCode::CONFLICT, "request_removed");
        let envelope = envelope(
            (who, who),
            Side::from_code(who).unwrap(),
            START,
            terms_of(&before, 2),
        );
        let refused = table.send(who, 2, &envelope).await;
        refused.assert_refused(StatusCode::CONFLICT, "request_removed");
    }
    // Each side's export has what both signed, and its own words beside it.
    for (who, notes) in [(1, vec!["Note 1"]), (2, vec!["Note 2", ""])] {
        let records = table.site.export(account(who)).await;
        let terms = records.iter().filter(|r| r["kind"] == "terms");
        let terms: Vec<_> = terms.map(|r| &r["data"]).collect();
        let exported: Vec<_> = terms.iter().map(|t| t["note"].as_str().unwrap()).collect();
        assert_eq!(exported, notes);
        let last = terms.last().unwrap();
        assert_eq!(
            (&last["terms"], &last["signatures"]),
            (&kept["terms"], &kept["signatures"])
        );
    }
    RequestRecords
        .lift_request(&mut conn, &key, [1; 16])
        .await
        .unwrap();
    assert_eq!(table.read(1).await.body, before);
}

#[sqlx::test(migrations = false)]
async fn a_side_reports_what_the_other_one_wrote(pool: PgPool) {
    let table = Table::start(pool).await;
    let key = ws_core::parse_hex(table.id.as_bytes()).unwrap();
    let reported = async |by: u8, lock: bool| {
        let mut conn = table.site.pool.acquire().await.unwrap();
        let read = RequestRecords
            .reported_request(&mut conn, &key, &account(by), lock)
            .await;
        read.unwrap()
    };
    let words = |title: &str, brief: &str, terms: Option<u32>| RequestWords {
        title: title.to_owned(),
        brief: brief.to_owned(),
        terms: terms.map(|number| RequestTermsWords {
            number,
            title: format!("Spring {number}"),
            agreed: "Name the studio.".to_owned(),
            parts: vec!["The door.".to_owned()],
            note: format!("Note {number}"),
        }),
        drafts: Vec::new(),
        answers: Vec::new(),
    };
    let what = |reported: Option<ReportedRequest>| reported.map(|r| (r.author, r.words));
    for lock in [false, true] {
        let sent = Some((account(1), words("From 1", "Two photos.", None)));
        assert_eq!(what(reported(2, lock).await), sent);
        // Who was asked wrote nothing yet.
        assert_eq!(reported(1, lock).await, None);
    }
    for (writer, number) in [(1, 1), (2, 2), (1, 3)] {
        let written = table.write(writer, version(number)).await;
        written.assert_status(StatusCode::CREATED);
    }
    // Each side is asked about the newest words of the other.
    let theirs = Some((account(2), words("", "", Some(2))));
    assert_eq!(what(reported(1, false).await), theirs);
    let theirs = Some((account(1), words("From 1", "Two photos.", Some(3))));
    assert_eq!(what(reported(2, false).await), theirs);
    // Nobody else may ask, though both wrote.
    assert_eq!(reported(3, false).await, None);
    // The time is that of the last of them.
    table
        .site
        .run(&[
            "UPDATE collaborations.requests SET sent_at = to_timestamp(5)",
            "UPDATE collaborations.terms SET written_at = to_timestamp(10 * number)",
        ])
        .await;
    assert_eq!(reported(1, false).await.unwrap().written_at, 20);
    assert_eq!(reported(2, false).await.unwrap().written_at, 30);

    let mut conn = table.site.pool.acquire().await.unwrap();
    for (author, newest) in [(1, 3), (2, 2)] {
        let held = RequestRecords
            .held_request(&mut conn, &key, &account(author))
            .await;
        let held = held.unwrap().unwrap();
        assert_eq!((held.newest, held.withheld), (Some(newest), false));
    }
    RequestRecords
        .withhold_request(&mut conn, &key, [1; 16])
        .await
        .unwrap();
    assert_eq!(reported(2, false).await, None);
    let held = RequestRecords
        .held_request(&mut conn, &key, &account(1))
        .await;
    assert!(held.unwrap().unwrap().withheld);
    let unknown = RequestRecords
        .held_request(&mut conn, &[9; 16], &account(1))
        .await;
    assert_eq!(unknown.unwrap(), None);
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_every_version(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree(1).await;
    for number in 2..=4 {
        table.write(2, version(number)).await;
    }
    let shown = table.read(2).await.body;
    let records = table.site.export(account(2)).await;
    let (terms, others): (Vec<_>, Vec<_>) = records.iter().partition(|r| r["kind"] == "terms");
    let kinds: Vec<_> = others.iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["setting", "request_received"]);
    let numbers: Vec<_> = terms.iter().map(|r| &r["data"]["number"]).collect();
    assert_eq!(numbers, [4, 3, 2, 1]);
    let mut first = shown["versions"][2].clone();
    first["request"] = json!(table.id);
    assert_eq!(terms[3]["data"], first);
}
