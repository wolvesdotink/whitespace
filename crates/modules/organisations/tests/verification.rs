//! What an owner and a stranger see while an organisation is verified by
//! its website. The websites are a stand-in for the hub's fetcher.

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::{Reply, Site, TestStanding, account, hex, notice};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Semaphore;
use ws_core::{PublishedPages, parse_hex};
use ws_fetch::{Answer, CheckedAddress, Egress, FetchError};
use ws_organisations::{
    OrganisationRecords, Organisations, ReadFuture, RecordFuture, WebsiteReader, look_again,
};

/// The status and the body of a website, or how the fetch fails.
type Served = Result<(u16, String), FetchError>;

/// What the websites answer, by host name.
#[derive(Clone)]
struct Web {
    answers: Arc<Mutex<HashMap<String, Served>>>,
    /// The code in the DNS of a website, by host name.
    records: Arc<Mutex<HashMap<String, String>>>,
    /// Gets a permit when a fetch starts.
    started: Arc<Semaphore>,
    /// A fetch ends when it can take a permit.
    finish: Arc<Semaphore>,
}

impl WebsiteReader for Web {
    fn read<'a>(&'a self, website: &'a CheckedAddress, _: &'a Egress) -> ReadFuture<'a> {
        Box::pin(async move {
            self.started.add_permits(1);
            self.finish.acquire().await.unwrap().forget();
            let answer = self.answers.lock().unwrap().get(website.name()).cloned();
            let (status, body) = answer.unwrap_or(Err(FetchError::NameNotResolved))?;
            Ok(Answer {
                retry_after: None,
                status,
                content_type: None,
                body: body.into(),
            })
        })
    }

    fn has_record<'a>(
        &'a self,
        website: &'a CheckedAddress,
        code: &'a str,
        _: &'a Egress,
    ) -> RecordFuture<'a> {
        let record = self.records.lock().unwrap().get(website.name()).cloned();
        Box::pin(async move {
            let record = record.ok_or(FetchError::Unavailable)?;
            Ok(record == code)
        })
    }
}

impl Web {
    async fn start(pool: PgPool) -> (Site, Self) {
        let web = Self {
            answers: Arc::default(),
            records: Arc::default(),
            started: Arc::new(Semaphore::new(0)),
            finish: Arc::new(Semaphore::new(1000)),
        };
        let site = Site::with(pool, Organisations::with_reader(web.clone())).await;
        (site, web)
    }

    fn serve(&self, host: &str, answer: Result<(u16, &str), FetchError>) {
        let answer = answer.map(|(status, body)| (status, body.to_owned()));
        self.answers.lock().unwrap().insert(host.to_owned(), answer);
    }

    fn fetches(&self) -> usize {
        self.started.available_permits()
    }
}

/// The code of `website` for the organisation.
async fn code(site: &Site, caller: u8, org: &str, website: &str) -> String {
    let reply = site.set_website(caller, org, website).await;
    let body = reply.assert_status(StatusCode::OK);
    body["code"].as_str().unwrap().to_owned()
}

/// A check now, as if the last one were long ago.
async fn check(site: &Site, caller: u8, org: &str) -> Reply {
    site.run(&["UPDATE organisations.organisations SET website_checked_at = NULL"])
        .await;
    check_again(site, caller, org).await
}

async fn check_again(site: &Site, caller: u8, org: &str) -> Reply {
    let path = format!("/{org}/website/check");
    site.ask("POST", account(caller), &path).await
}

async fn get(site: &Site, caller: u8, org: &str) -> Reply {
    site.ask("GET", account(caller), &format!("/{org}")).await
}

/// An organisation of the new account `owner`, verified for example.org.
async fn verified(site: &Site, web: &Web, owner: u8) -> String {
    let org = site.org_of(owner).await;
    site.set_notice(owner, &org).await;
    let code = code(site, owner, &org, "https://example.org").await;
    web.serve("example.org", Ok((200, &code)));
    let reply = check(site, owner, &org).await;
    assert_eq!(reply.assert_status(StatusCode::OK)["verified"], true);
    org
}

/// Until the check succeeds, a stranger gets the answer of an organisation
/// that does not exist.
#[sqlx::test]
async fn the_page_is_public_from_the_verification_on(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = site.org_of(1).await;
    site.person(9).await;
    let nothing = get(&site, 9, &hex(&[0xaa; 16])).await;
    nothing.assert_refused(StatusCode::NOT_FOUND, "not_found");
    let private = async |state: &str| {
        let reply = get(&site, 9, &org).await;
        assert_eq!(reply, nothing, "{state}");
    };

    check(&site, 1, &org)
        .await
        .assert_refused(StatusCode::CONFLICT, "legal_notice_missing");
    site.set_notice(1, &org).await;
    check(&site, 1, &org)
        .await
        .assert_refused(StatusCode::CONFLICT, "website_missing");
    private("with a legal notice").await;

    let named = site.set_website(1, &org, "https://example.org:443").await;
    let named = named.assert_status(StatusCode::OK);
    let code = named["code"].as_str().unwrap();
    assert_eq!(
        named,
        &json!({
            "website": "https://example.org",
            "file": "https://example.org/.well-known/whitespace-verification.txt",
            "record": "_whitespace-verification.example.org",
            "code": code,
        })
    );
    private("with a website").await;
    web.serve("example.org", Ok((404, "")));
    check(&site, 1, &org).await;
    private("after a check that failed").await;

    web.serve("example.org", Ok((200, &format!("\u{feff}{code}\r\n"))));
    let owner = check(&site, 1, &org).await;
    let owner = owner.assert_status(StatusCode::OK);
    assert_eq!(owner["role"], "owner");
    assert!(owner["verified_at"].as_i64().unwrap() > 0);
    let page = get(&site, 9, &org).await;
    assert_eq!(
        page.assert_status(StatusCode::OK),
        &json!({
            "id": org,
            "name": "Acme",
            "description": "",
            "verified": true,
            "verified_at": owner["verified_at"],
            "website": "https://example.org",
            "legal_notice": notice(),
        })
    );
    let members = site
        .ask("GET", account(9), &format!("/{org}/members"))
        .await;
    members.assert_refused(StatusCode::NOT_FOUND, "not_found");

    // A replayed creation is no way to the page for its former owner.
    site.join(&org, 2, 3).await;
    site.ask("POST", account(1), &format!("/{org}/leave")).await;
    let replayed = site.create(account(1), "Acme", "", 1).await;
    replayed.assert_refused(StatusCode::NOT_FOUND, "not_found");
}

#[sqlx::test]
async fn a_failed_check_says_what_to_correct_and_nothing_of_the_network(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = site.org_of(1).await;
    site.set_notice(1, &org).await;
    let code = code(&site, 1, &org, "https://example.org").await;
    let twice = format!("{code}\n{code}");
    for (answer, status, expected) in [
        (Ok((404, code.as_str())), 422, "website_file_missing"),
        (Err(FetchError::TooLarge(404)), 422, "website_file_missing"),
        (
            Err(FetchError::TooLarge(200)),
            422,
            "website_file_too_large",
        ),
        (Ok((301, code.as_str())), 422, "website_redirects"),
        (Ok((200, "")), 422, "website_file_wrong"),
        (Ok((200, &twice)), 422, "website_file_wrong"),
        (Err(FetchError::Encoded(200)), 422, "website_file_wrong"),
        (Err(FetchError::NoSlot), 503, "website_check_busy"),
    ] {
        let label = format!("{answer:?}");
        web.serve("example.org", answer);
        let reply = check(&site, 1, &org).await;
        assert_eq!(reply.status.as_u16(), status, "{label}");
        assert_eq!(reply.body["code"], expected, "{label}");
    }

    web.serve("example.org", Err(FetchError::AddressNotGlobal));
    let inside = check(&site, 1, &org).await;
    inside.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "website_unreachable");
    for error in [
        FetchError::NameNotResolved,
        FetchError::TooManyAddresses,
        FetchError::ConnectTimeout,
        FetchError::Tls,
        FetchError::Unavailable,
    ] {
        web.serve("example.org", Err(error.clone()));
        assert_eq!(check(&site, 1, &org).await.body, inside.body, "{error:?}");
    }
    assert_eq!(get(&site, 1, &org).await.body["verified"], false);
}

/// Here the website itself does not answer. Until the record is the code of
/// this organisation, the refusal speaks of the file.
#[sqlx::test]
async fn a_dns_record_with_the_code_verifies_without_the_file(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = site.org_of(1).await;
    site.set_notice(1, &org).await;
    let code = code(&site, 1, &org, "https://example.org").await;
    let set = |record: &str| {
        let record = record.to_owned();
        web.records
            .lock()
            .unwrap()
            .insert("example.org".to_owned(), record);
    };
    set("another code");
    let reply = check(&site, 1, &org).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "website_unreachable");
    set(&code);
    let reply = check(&site, 1, &org).await;
    assert_eq!(reply.assert_status(StatusCode::OK)["verified"], true);
}

/// The process hangs up, which is the hub's fault and not the website's.
#[sqlx::test]
async fn the_process_that_the_hub_names_fetches(pool: PgPool) {
    let socket = std::env::temp_dir().join(format!("ws-organisations-{}", std::process::id()));
    let process = tokio::net::UnixListener::bind(&socket).unwrap();
    let site = Site::with_state(pool, Organisations::new(), |state| {
        state.with_extension(Egress::Process(socket.clone()))
    })
    .await;
    let org = site.org_of(1).await;
    site.set_notice(1, &org).await;
    code(&site, 1, &org, "https://nowhere.invalid").await;
    let hang_up = async {
        while let Ok(asked) = process.accept().await {
            drop(asked);
        }
    };
    tokio::select! {
        reply = check(&site, 1, &org) => reply.assert_status(StatusCode::INTERNAL_SERVER_ERROR),
        () = hang_up => unreachable!(),
    };
    std::fs::remove_file(socket).unwrap();
}

/// The page stands until the last look, and one that finds the code or cannot
/// look tells nobody anything.
#[sqlx::test]
async fn a_verification_ends_after_two_weeks_of_looks_without_the_code(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = verified(&site, &web, 1).await;
    site.person(9).await;
    site.join(&org, 2, 2).await;
    let code = code(&site, 1, &org, "https://example.org").await;
    let events = async || -> Vec<Value> {
        let told = "SELECT payload FROM ws_core.events
                    WHERE topic = 'organisations.website_unproven' ORDER BY occurred_at";
        sqlx::query_scalar(told)
            .fetch_all(&site.pool)
            .await
            .unwrap()
    };
    let look = async || look_again(&site.pool, &web, &Egress::Own).await.unwrap();
    let look_when_due = async || {
        site.run(&["UPDATE organisations.verified_websites SET next_look_at = now()"])
            .await;
        look().await;
    };
    let fetched = web.fetches();
    look().await;
    assert_eq!(web.fetches(), fetched, "none is due yet");
    look_when_due().await;
    look().await;
    assert_eq!(web.fetches(), fetched + 1, "one look when it is due");
    web.serve("example.org", Err(FetchError::NoProcess));
    look_when_due().await;
    assert_eq!(events().await, [] as [Value; 0]);

    let told = |ended: bool| json!({"organisation": org, "account": hex(&[1; 16]), "ended": ended});
    let mut expected = vec![told(false)];
    web.serve("example.org", Err(FetchError::Unavailable));
    look_when_due().await;
    assert_eq!(events().await, expected);
    web.serve("example.org", Ok((200, &code)));
    look_when_due().await;
    web.serve("example.org", Ok((404, "")));
    for look in 1..=14 {
        get(&site, 9, &org).await.assert_status(StatusCode::OK);
        look_when_due().await;
        if [1, 11, 14].contains(&look) {
            expected.push(told(look == 14));
        }
        assert_eq!(events().await, expected, "after look {look}");
    }
    let page = get(&site, 9, &org).await;
    page.assert_refused(StatusCode::NOT_FOUND, "not_found");
    web.serve("example.org", Ok((200, &code)));
    check(&site, 1, &org).await.assert_status(StatusCode::OK);
    get(&site, 9, &org).await.assert_status(StatusCode::OK);
}

/// Two organisations name one website. Each code counts for its own, and
/// the website is verified for the one whose code it held last.
#[sqlx::test]
async fn a_code_counts_for_one_organisation_and_one_website(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let old = verified(&site, &web, 1).await;
    let new = site.org_of(2).await;
    site.set_notice(2, &new).await;
    let code_of_new = code(&site, 2, &new, "https://example.org").await;
    let reply = check(&site, 2, &new).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "website_file_wrong");

    web.serve("example.org", Ok((200, &code_of_new)));
    check(&site, 2, &new).await.assert_status(StatusCode::OK);
    get(&site, 1, &new).await.assert_status(StatusCode::OK);
    get(&site, 2, &old)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "not_found");
    let reply = check(&site, 1, &old).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "website_file_wrong");

    // The same website keeps the code and the verification.
    let same = code(&site, 2, &new, "https://example.org").await;
    assert_eq!(same, code_of_new);
    assert_eq!(get(&site, 2, &new).await.body["verified"], true);
    // Another one ends the verification, and the old code is no proof of it.
    site.set_website(2, &new, "https://example.net").await;
    get(&site, 1, &new)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "not_found");
    web.serve("example.net", Ok((200, &code_of_new)));
    let reply = check(&site, 2, &new).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "website_file_wrong");
}

/// Only whoever proves the website learns that it is held, and only the
/// reversal frees it, whatever the owner of the removed page did meanwhile.
#[sqlx::test]
async fn a_removed_page_holds_its_website_until_the_removal_is_reversed(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let records = OrganisationRecords(Box::new(TestStanding));
    let new = site.org_of(9).await;
    site.set_notice(9, &new).await;
    for (case, before) in [
        "nothing",
        "a new website before the decision",
        "a new website after it",
        "deleted before the decision",
        "deleted after it",
    ]
    .into_iter()
    .enumerate()
    {
        let owner = u8::try_from(case).unwrap() + 1;
        let old = verified(&site, &web, owner).await;
        let id = parse_hex::<16>(old.as_bytes()).unwrap();
        let act = async || {
            if before.starts_with("a new website") {
                site.set_website(owner, &old, "https://example.net").await;
            } else if before.starts_with("deleted") {
                site.ask("DELETE", account(owner), &format!("/{old}")).await;
            }
        };
        if before.ends_with("before the decision") {
            act().await;
        }
        let mut conn = site.pool.acquire().await.unwrap();
        let reported = Some("https://example.org");
        let removal = records.withhold(&mut conn, &id, reported, [owner; 16]);
        removal.await.unwrap();
        if before.ends_with("after it") {
            act().await;
        }

        let code_of_new = code(&site, 9, &new, "https://example.org").await;
        web.serve("example.org", Ok((200, "no code")));
        let reply = check(&site, 9, &new).await;
        reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "website_file_wrong");
        web.serve("example.org", Ok((200, &code_of_new)));
        let reply = check(&site, 9, &new).await;
        assert_eq!(reply.body["code"], "website_held", "{before}");
        assert_eq!(get(&site, 9, &new).await.body["verified"], false);

        records.lift(&mut conn, &id, [owner; 16]).await.unwrap();
        let reply = check(&site, 9, &new).await;
        assert_eq!(reply.body["verified"], true, "{before}");
        site.set_website(9, &new, "https://example.com").await;
    }

    // A page that changed its website since the report holds both, with and
    // without `www.`.
    let old = verified(&site, &web, 7).await;
    let id = parse_hex::<16>(old.as_bytes()).unwrap();
    let mut conn = site.pool.acquire().await.unwrap();
    let removal = records.withhold(&mut conn, &id, Some("https://www.example.net"), [7; 16]);
    removal.await.unwrap();
    for host in ["www.example.org", "example.net"] {
        let code = code(&site, 9, &new, &format!("https://{host}")).await;
        web.serve(host, Ok((200, &code)));
        let reply = check(&site, 9, &new).await;
        reply.assert_refused(StatusCode::CONFLICT, "website_held");
    }
}

#[sqlx::test]
async fn a_check_waits_for_a_removal_under_way(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let new = site.org_of(9).await;
    site.set_notice(9, &new).await;
    let code = code(&site, 9, &new, "https://example.org").await;
    web.serve("example.org", Ok((200, &code)));

    // The reported organisation is gone, so no row stands for the website.
    let mut tx = site.pool.begin().await.unwrap();
    OrganisationRecords(Box::new(TestStanding))
        .withhold(&mut tx, &[1; 16], Some("https://example.org"), [1; 16])
        .await
        .unwrap();
    let (reply, ()) = tokio::join!(check(&site, 9, &new), async {
        site.until_waiting(1).await;
        tx.commit().await.unwrap();
    });
    reply.assert_refused(StatusCode::CONFLICT, "website_held");
}

/// The mark speaks of the website alone, which a new name leaves as it was.
#[sqlx::test]
async fn new_words_show_on_the_public_page_which_stays_verified(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = verified(&site, &web, 1).await;
    site.person(9).await;
    let mut page = get(&site, 9, &org).await.body;
    let changed = site.set_words(1, &org, " Acme North ", "New").await;
    assert_eq!(changed.assert_status(StatusCode::OK)["role"], "owner");
    page["name"] = json!("Acme North");
    page["description"] = json!("New");
    assert_eq!(get(&site, 9, &org).await.body, page);
}

/// The fetch holds no lock: the changes go through while it runs.
#[sqlx::test]
async fn a_change_during_the_check_ends_it(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 3).await;
    site.set_notice(1, &org).await;
    web.finish.forget_permits(1000);
    for (change, status, expected) in [
        ("website", StatusCode::CONFLICT, "website_changed"),
        ("role", StatusCode::FORBIDDEN, "forbidden"),
    ] {
        let code = code(&site, 1, &org, "https://example.org").await;
        web.serve("example.org", Ok((200, &code)));
        let running = tokio::spawn({
            let (site, org) = (site.clone(), org.clone());
            async move { check(&site, 1, &org).await }
        });
        web.started.acquire().await.unwrap().forget();
        let changed = async {
            if change == "website" {
                site.set_website(1, &org, "https://example.net").await
            } else {
                site.set_role(2, &org, 1, "admin").await
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), changed)
            .await
            .expect("a change waits for the fetch")
            .assert_status(StatusCode::OK);
        web.finish.add_permits(1);
        running.await.unwrap().assert_refused(status, expected);
        assert_eq!(
            get(&site, 2, &org).await.body["verified"],
            false,
            "{change}"
        );
    }
}

#[sqlx::test]
async fn one_organisation_is_checked_once_a_minute(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = site.org_of(1).await;
    site.set_notice(1, &org).await;
    site.set_website(1, &org, "https://example.org").await;
    check(&site, 1, &org).await;
    site.set_website(1, &org, "https://example.net").await;
    let reply = check_again(&site, 1, &org).await;
    reply.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    let wait: u64 = reply.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    assert_eq!(web.fetches(), 1);

    site.run(&["UPDATE organisations.organisations
                SET website_checked_at = now() - interval '61 seconds'"])
        .await;
    check_again(&site, 1, &org).await;
    assert_eq!(web.fetches(), 2);

    // A verified one answers a repeat without a fetch.
    let org = verified(&site, &web, 2).await;
    let reply = check_again(&site, 2, &org).await;
    assert_eq!(reply.assert_status(StatusCode::OK)["verified"], true);
    assert_eq!(web.fetches(), 3);
}

#[sqlx::test]
async fn only_an_owner_verifies_and_every_input_has_its_rule(pool: PgPool) {
    let (site, _web) = Web::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 2).await;
    for reply in [
        site.set_words(2, &org, "Other", "").await,
        site.set_notice(2, &org).await,
        site.set_website(2, &org, "https://example.org").await,
        check(&site, 2, &org).await,
    ] {
        reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    }
    let long = "a".repeat(301);
    for (field, value, code) in [
        ("entity", "Acme\nUG", "invalid_legal_entity"),
        ("entity", " ", "invalid_legal_entity"),
        ("address", &long, "invalid_legal_address"),
        ("contact", "...", "invalid_legal_contact"),
    ] {
        let mut body = notice();
        body[field] = json!(value);
        let path = format!("/{org}/legal-notice");
        let reply = site.tell("PUT", account(1), &path, body).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, code);
    }
    for website in [
        "http://example.org",
        "https://example.org/",
        "https://example.org/shop",
        "https://127.0.0.1",
        "https://example.org:8443",
    ] {
        let reply = site.set_website(1, &org, website).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_website");
    }
}

/// The notice of a sole trader is in the owner's export and in no other
/// member's, and goes with the last owner's account. A change of it keeps
/// the verification.
#[sqlx::test]
async fn the_legal_notice_follows_its_owner(pool: PgPool) {
    let (site, web) = Web::start(pool).await;
    let org = verified(&site, &web, 1).await;
    let changed = site.set_notice(1, &org).await;
    assert_eq!(changed.assert_status(StatusCode::OK)["verified"], true);
    let admin = site.join(&org, 2, 2).await;
    for (caller, website, notice) in [
        (account(1), json!("https://example.org"), notice()),
        (admin, Value::Null, Value::Null),
    ] {
        let data = &site.export(caller).await[0]["data"];
        assert_eq!(
            (&data["website"], &data["legal_notice"]),
            (&website, &notice)
        );
    }

    site.erase(1).await;
    let left = get(&site, 2, &org).await;
    assert_eq!(left.body["role"], "owner");
    assert_eq!(left.body["legal_notice"], Value::Null);
    site.person(9).await;
    get(&site, 9, &org)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "not_found");
}
