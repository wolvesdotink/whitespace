//! The client against a stub API on 127.0.0.1, over real TCP: what a list
//! of servers holds, what a list of volumes holds, what a reboot answers,
//! what a read of a reboot answers, which hours a load has, what each failure gives, and where the
//! token goes.

use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use serde_json::{Value, json};
use time::macros::datetime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use ws_hetzner::{
    Action, ActionStatus, Error, Hetzner, LoadHour, Location, MAX_ACTION_LEN, MAX_CODE_LEN,
    MAX_METRICS_LEN, MAX_PAGE_LEN, MAX_PAGES, Reboot, Server, ServerType, Status, Token, Volume,
    VolumeStatus,
};

const SECRET: &str = "made-up-token-0123456789";

/// A stub that answers each connection with the next of `answers` and
/// returns the request heads it read.
async fn stub(answers: Vec<Vec<u8>>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1/", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let mut heads = Vec::new();
        for answer in answers {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0u8; 1];
                if socket.read(&mut byte).await.unwrap() == 0 {
                    break;
                }
                head.push(byte[0]);
            }
            heads.push(String::from_utf8(head).unwrap());
            // The client may stop reading at its bound and close.
            let _ = socket.write_all(&answer).await;
        }
        heads
    });
    (base, served)
}

fn answer(status: u16, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} X\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// The recorded server, with `change` applied.
fn recorded(change: impl FnOnce(&mut Value)) -> Value {
    let mut server: Value = serde_json::from_str(include_str!("server.json")).unwrap();
    change(&mut server);
    server
}

/// A page of the list `name`.
fn listed(
    name: &str,
    page: u32,
    next: Option<u32>,
    total: Option<u64>,
    items: Vec<Value>,
) -> Vec<u8> {
    let body = json!({
        name: items,
        "meta": { "pagination": {
            "page": page, "per_page": 50, "previous_page": null,
            "next_page": next, "last_page": null, "total_entries": total,
        }},
    });
    answer(
        200,
        "content-type: application/json\r\n",
        body.to_string().as_bytes(),
    )
}

fn page(page: u32, next: Option<u32>, total: Option<u64>, servers: Vec<Value>) -> Vec<u8> {
    listed("servers", page, next, total, servers)
}

/// The recorded volume, with `change` applied.
fn recorded_volume(change: impl FnOnce(&mut Value)) -> Value {
    let mut vol = json!({
        "id": 100, "name": "example-database-data", "status": "available",
        "size": 50, "created": "2026-11-02T09:30:00+00:00",
        "server": 4711,
        "assignee": {"id": 4711, "type": "server"},
        "location": {"name": "fsn1", "country": "DE"},
        "linux_device": "/dev/disk/by-id/scsi-0HC_Volume_100",
        "protection": {"delete": true},
        "labels": {"service": "example", "role": "database"},
        "format": "ext4"
    });
    change(&mut vol);
    vol
}

fn client(base: &str) -> Hetzner {
    Hetzner::with_base(base, Token::new(SECRET).unwrap()).unwrap()
}

/// Asserts that the stub was asked for page after page of `list`, each time
/// with the token.
fn assert_pages_asked(list: &str, heads: &[String]) {
    for (n, head) in heads.iter().enumerate() {
        let page = n + 1;
        let line = format!("GET /v1/{list}?sort=id:asc&page={page}&per_page=50 HTTP/1.1\r\n");
        assert!(head.starts_with(&line), "{head}");
        let token = format!("authorization: bearer {SECRET}\r\n");
        assert!(head.to_lowercase().contains(&token), "{head}");
    }
}

#[tokio::test]
async fn two_pages_become_one_list_in_order_whatever_else_they_hold() {
    let second = recorded(|s| {
        s["id"] = json!(4712);
        s["name"] = json!("example-worker-1");
        s["status"] = json!("a-status-of-later");
        s["labels"] = json!({ "service": "example", "role": "worker" });
        s["a_field_of_later"] = json!({ "nested": [1, 2] });
    });
    let (base, served) = stub(vec![
        page(1, Some(2), Some(2), vec![recorded(|_| {})]),
        page(2, None, Some(2), vec![second]),
    ])
    .await;

    let servers = client(&base).servers().await.unwrap();

    let server = |id, name: &str, status, role: &str| Server {
        id: NonZeroU64::new(id).unwrap(),
        name: name.to_owned(),
        status,
        server_type: ServerType {
            name: "cpx22".to_owned(),
            cores: 2,
            memory_gb: 4.0,
            disk_gb: 80,
        },
        location: Location {
            name: "fsn1".to_owned(),
            country: "DE".to_owned(),
        },
        created: datetime!(2026-11-02 09:30 UTC),
        labels: BTreeMap::from([
            ("role".to_owned(), role.to_owned()),
            ("service".to_owned(), "example".to_owned()),
        ]),
    };
    assert_eq!(
        servers,
        [
            server(4711, "example-hub-1", Status::Running, "hub"),
            server(4712, "example-worker-1", Status::Unrecognised, "worker"),
        ]
    );
    assert_pages_asked("servers", &served.await.unwrap());
}

#[tokio::test]
async fn a_volume_holds_its_fields_and_reads_assignee_not_server() {
    let attached = recorded_volume(|_| {});
    let detached = recorded_volume(|v| {
        v["id"] = json!(101);
        v["name"] = json!("detached");
        v["status"] = json!("creating");
        v["assignee"] = Value::Null;
        v["server"] = Value::Null;
        v["protection"] = json!({"delete": false});
        v["labels"] = json!({});
    });
    let non_server_assignee = recorded_volume(|v| {
        v["id"] = json!(102);
        v["name"] = json!("other-assignee");
        v["assignee"] = json!({"id": 999, "type": "load_balancer"});
        v["server"] = json!(999);
    });
    let unknown_status = recorded_volume(|v| {
        v["id"] = json!(103);
        v["name"] = json!("future-status");
        v["status"] = json!("resizing");
    });
    let (base, served) = stub(vec![
        listed("volumes", 1, Some(2), Some(4), vec![attached, detached]),
        listed(
            "volumes",
            2,
            None,
            Some(4),
            vec![non_server_assignee, unknown_status],
        ),
    ])
    .await;

    let volumes = client(&base).volumes().await.unwrap();

    assert_eq!(volumes.len(), 4);
    assert_eq!(
        volumes[0],
        Volume {
            id: NonZeroU64::new(100).unwrap(),
            name: "example-database-data".to_owned(),
            status: VolumeStatus::Available,
            size_gb: 50,
            location: Location {
                name: "fsn1".to_owned(),
                country: "DE".to_owned(),
            },
            created: datetime!(2026-11-02 09:30 UTC),
            server: Some(NonZeroU64::new(4711).unwrap()),
            protection_delete: true,
            labels: BTreeMap::from([
                ("role".to_owned(), "database".to_owned()),
                ("service".to_owned(), "example".to_owned()),
            ]),
        }
    );
    assert_eq!(volumes[1].server, None, "detached");
    assert!(!volumes[1].protection_delete, "not protected");
    assert_eq!(volumes[1].status, VolumeStatus::Creating);
    assert_eq!(
        volumes[2].server, None,
        "a non-server assignee is treated as not attached"
    );
    assert_eq!(volumes[3].status, VolumeStatus::Unrecognised);
    assert_pages_asked("volumes", &served.await.unwrap());
}

/// How a stub fails the client.
enum Stub {
    Answers(Vec<Vec<u8>>),
    /// Nothing listens on the port.
    Refused,
    /// Takes the connection and never answers.
    Silent,
}

#[test]
fn each_failure_has_its_error() {
    let status = |code, body: &str| Stub::Answers(vec![answer(code, "", body.as_bytes())]);
    let server_page = |change: fn(&mut Value)| {
        Stub::Answers(vec![page(1, None, Some(1), vec![recorded(change)])])
    };
    let with_id = |id: u64| recorded(|s| s["id"] = json!(id));
    let endless = (1..=MAX_PAGES)
        .map(|n| page(n, Some(n + 1), None, vec![with_id(n.into())]))
        .collect();
    let cases: Vec<(&str, Stub, Error)> = vec![
        (
            "token refused",
            status(401, r#"{"error":{"code":"unauthorized"}}"#),
            Error::TokenRefused,
        ),
        (
            "forbidden",
            status(403, r#"{"error":{"code":"forbidden"}}"#),
            Error::Forbidden,
        ),
        (
            "maintenance",
            status(403, r#"{"error":{"code":"maintenance"}}"#),
            Error::Unavailable,
        ),
        (
            "rate limit",
            Stub::Answers(vec![answer(429, "ratelimit-reset: 1767225600\r\n", b"{}")]),
            Error::RateLimited {
                reset: Some(datetime!(2026-01-01 00:00 UTC)),
            },
        ),
        (
            "rate limit reset far ahead",
            Stub::Answers(vec![answer(429, "ratelimit-reset: 4102444800\r\n", b"{}")]),
            Error::RateLimited { reset: None },
        ),
        (
            "rate limit without a time",
            status(429, ""),
            Error::RateLimited { reset: None },
        ),
        ("unavailable", status(503, ""), Error::Unavailable),
        (
            "another status",
            status(404, ""),
            Error::UnexpectedStatus(404),
        ),
        ("refused", Stub::Refused, Error::Unavailable),
        (
            "closed without an answer",
            Stub::Answers(vec![Vec::new()]),
            Error::Unavailable,
        ),
        ("too slow", Stub::Silent, Error::TimedOut),
        (
            "too large",
            Stub::Answers(vec![answer(200, "", &vec![b' '; MAX_PAGE_LEN + 1])]),
            Error::TooLarge,
        ),
        (
            "pages without end",
            Stub::Answers(endless),
            Error::TooManyPages,
        ),
        ("not JSON", status(200, "<html>"), Error::Malformed),
        (
            "next page goes back",
            Stub::Answers(vec![page(1, Some(1), None, vec![recorded(|_| {})])]),
            Error::Malformed,
        ),
        (
            "total changes between pages",
            Stub::Answers(vec![
                page(1, Some(2), Some(3), vec![with_id(1)]),
                page(2, None, Some(2), vec![with_id(3)]),
            ]),
            Error::Changed,
        ),
        (
            "an id on two pages",
            Stub::Answers(vec![
                page(1, Some(2), Some(2), vec![with_id(7)]),
                page(2, None, Some(2), vec![with_id(7)]),
            ]),
            Error::Changed,
        ),
        (
            "ids out of order on one page",
            Stub::Answers(vec![page(1, None, Some(2), vec![with_id(2), with_id(1)])]),
            Error::Malformed,
        ),
        (
            "total is not the count",
            Stub::Answers(vec![page(1, None, Some(2), vec![with_id(1)])]),
            Error::Changed,
        ),
        (
            "negative memory",
            server_page(|s| s["server_type"]["memory"] = json!(-4)),
            Error::Malformed,
        ),
        (
            "absurd memory",
            server_page(|s| s["server_type"]["memory"] = json!(1e300)),
            Error::Malformed,
        ),
        (
            "cores not whole",
            server_page(|s| s["server_type"]["cores"] = json!(2.5)),
            Error::Malformed,
        ),
        (
            "no cores",
            server_page(|s| s["server_type"]["cores"] = json!(0)),
            Error::Malformed,
        ),
        (
            "disk too large",
            server_page(|s| s["server_type"]["disk"] = json!(1u64 << 40)),
            Error::Malformed,
        ),
        (
            "id zero",
            server_page(|s| s["id"] = json!(0)),
            Error::Malformed,
        ),
        (
            "no labels",
            server_page(|s| s["labels"] = Value::Null),
            Error::Malformed,
        ),
        (
            "bad time",
            server_page(|s| s["created"] = json!("yesterday")),
            Error::Malformed,
        ),
    ];
    for (label, stub_kind, expected) in cases {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        runtime.enable_all();
        // Only the silent stub needs time to pass: on the paused clock the
        // time limits fire as soon as nothing else can run.
        if matches!(stub_kind, Stub::Silent) {
            runtime.start_paused(true);
        }
        let got = runtime.build().unwrap().block_on(async {
            let (base, _held) = match stub_kind {
                Stub::Answers(answers) => {
                    let (base, served) = stub(answers).await;
                    (base, Some(served))
                }
                Stub::Refused => {
                    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                    (
                        format!("http://{}/v1", listener.local_addr().unwrap()),
                        None,
                    )
                }
                Stub::Silent => {
                    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let base = format!("http://{}/v1", listener.local_addr().unwrap());
                    (
                        base,
                        Some(tokio::spawn(async move {
                            let _socket = listener.accept().await;
                            std::future::pending::<Vec<String>>().await
                        })),
                    )
                }
            };
            client(&base).servers().await
        });
        assert_eq!(got, Err(expected), "{label}");
    }
}

#[tokio::test]
async fn a_volumes_page_with_a_broken_member_is_malformed() {
    let vol_page =
        |change: fn(&mut Value)| listed("volumes", 1, None, Some(1), vec![recorded_volume(change)]);
    let no_next_page = json!({
        "volumes": [recorded_volume(|_| {})],
        "meta": {"pagination": {"page": 1}},
    });
    for (label, page) in [
        ("size zero", vol_page(|v| v["size"] = json!(0))),
        (
            "size too large",
            vol_page(|v| v["size"] = json!(1u64 << 40)),
        ),
        ("id zero", vol_page(|v| v["id"] = json!(0))),
        ("bad time", vol_page(|v| v["created"] = json!("yesterday"))),
        (
            "no assignee member",
            vol_page(|v| drop(v.as_object_mut().unwrap().remove("assignee"))),
        ),
        (
            "assignee id zero",
            vol_page(|v| v["assignee"] = json!({"id": 0, "type": "server"})),
        ),
        (
            "no next_page member",
            answer(200, "", no_next_page.to_string().as_bytes()),
        ),
    ] {
        let (base, _served) = stub(vec![page]).await;
        let got = client(&base).volumes().await;
        assert_eq!(got, Err(Error::Malformed), "{label}");
    }
}

#[tokio::test]
async fn a_reboot_answers_the_accepted_action_or_why_not() {
    let action = |command: &str, server: u64, status: &str| {
        let body = json!({"action": {
            "id": 13, "command": command, "status": status, "progress": 0,
            "started": "2026-12-21T09:30:00+00:00", "finished": null,
            "resources": [{"id": server, "type": "server"}], "error": null,
        }});
        answer(201, "", body.to_string().as_bytes())
    };
    let error = |status, code: &str| {
        let body = json!({"error": {"code": code, "message": "text from strangers"}});
        answer(status, "", body.to_string().as_bytes())
    };
    let accepted = |status| {
        Ok(Action {
            id: NonZeroU64::new(13).unwrap(),
            status,
        })
    };
    let cases = [
        (
            "running",
            action("reboot_server", 4711, "running"),
            accepted(ActionStatus::Running),
        ),
        (
            "a later status",
            action("reboot_server", 4711, "paused"),
            accepted(ActionStatus::Unrecognised),
        ),
        (
            "another command",
            action("reset_server", 4711, "running"),
            Err(Error::Malformed),
        ),
        (
            "another server",
            action("reboot_server", 4712, "running"),
            Err(Error::Malformed),
        ),
        (
            "too large",
            answer(201, "", &vec![b' '; MAX_ACTION_LEN + 1]),
            Err(Error::TooLarge),
        ),
        ("not found", error(404, "not_found"), Err(Error::NotFound)),
        ("locked", error(423, "locked"), Err(Error::Busy)),
        ("protected", error(423, "protected"), Err(Error::Busy)),
        ("conflict", error(409, "conflict"), Err(Error::Busy)),
        (
            "unavailable resource",
            error(412, "resource_unavailable"),
            Err(Error::Busy),
        ),
        ("read only", error(403, "forbidden"), Err(Error::Forbidden)),
        (
            "maintenance",
            error(403, "maintenance"),
            Err(Error::Unavailable),
        ),
        (
            "token refused",
            error(401, "unauthorized"),
            Err(Error::TokenRefused),
        ),
        (
            "rate limit",
            error(429, "rate_limit_exceeded"),
            Err(Error::RateLimited { reset: None }),
        ),
        (
            "invalid input",
            error(422, "invalid_input"),
            Err(Error::UnexpectedStatus(422)),
        ),
        ("down", error(503, "unavailable"), Err(Error::Unavailable)),
    ];
    for (label, reply, expected) in cases {
        let (base, served) = stub(vec![reply]).await;
        let server = NonZeroU64::new(4711).unwrap();
        assert_eq!(client(&base).reboot(server).await, expected, "{label}");
        let head = served.await.unwrap().join("").to_lowercase();
        assert!(
            head.starts_with("post /v1/servers/4711/actions/reboot http/1.1\r\n")
                && head.contains(&format!("authorization: bearer {SECRET}\r\n")),
            "{label}: {head}"
        );
    }
}

#[tokio::test]
async fn a_read_of_a_reboot_answers_how_it_stands_or_that_there_is_none() {
    fn action(change: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut action = json!({
            "id": 13, "command": "reboot_server", "status": "running", "progress": 40,
            "started": "2026-12-21T09:30:00+00:00", "finished": null,
            "resources": [{"id": 4711, "type": "server"}], "error": null,
        });
        change(&mut action);
        answer(200, "", json!({"action": action}).to_string().as_bytes())
    }
    let failed = |code: String| {
        action(move |a| {
            a["status"] = json!("error");
            a["error"] = json!({"code": code, "message": "text from strangers"});
        })
    };
    let reboot = |status, error_code: Option<&str>| {
        Ok(Reboot {
            server: NonZeroU64::new(4711).unwrap(),
            status,
            error_code: error_code.map(str::to_owned),
        })
    };
    let cases = [
        (
            "running",
            action(|_| {}),
            reboot(ActionStatus::Running, None),
        ),
        (
            "success",
            action(|a| a["status"] = json!("success")),
            reboot(ActionStatus::Success, None),
        ),
        (
            "error",
            failed("action_failed".into()),
            reboot(ActionStatus::Error, Some("action_failed")),
        ),
        (
            "error with a code of no form",
            failed("Action failed!".into()),
            reboot(ActionStatus::Error, None),
        ),
        (
            "error with a code too long",
            failed("a".repeat(MAX_CODE_LEN + 1)),
            reboot(ActionStatus::Error, None),
        ),
        (
            "another command",
            action(|a| a["command"] = json!("reset_server")),
            Err(Error::NotFound),
        ),
        (
            "another resource",
            action(|a| a["resources"][0]["type"] = json!("volume")),
            Err(Error::NotFound),
        ),
        (
            "two servers",
            action(|a| {
                a["resources"] = json!([{"id": 1, "type": "server"}, {"id": 2, "type": "server"}])
            }),
            Err(Error::NotFound),
        ),
        (
            "another action",
            action(|a| a["id"] = json!(14)),
            Err(Error::Malformed),
        ),
        (
            "too large",
            answer(200, "", &vec![b' '; MAX_ACTION_LEN + 1]),
            Err(Error::TooLarge),
        ),
        ("not found", answer(404, "", b"{}"), Err(Error::NotFound)),
        ("down", answer(503, "", b"{}"), Err(Error::Unavailable)),
    ];
    for (label, reply, expected) in cases {
        let (base, served) = stub(vec![reply]).await;
        let id = NonZeroU64::new(13).unwrap();
        assert_eq!(client(&base).read_reboot(id).await, expected, "{label}");
        let head = served.await.unwrap().join("").to_lowercase();
        assert!(
            head.starts_with("get /v1/actions/13 http/1.1\r\n")
                && head.contains(&format!("authorization: bearer {SECRET}\r\n")),
            "{label}: {head}"
        );
    }
}

#[tokio::test]
async fn a_load_has_the_hours_with_numbers_and_no_zero_for_a_gap() {
    let from = datetime!(2026-12-20 14:00 UTC);
    let start = from.unix_timestamp();
    // Twelve samples an hour, from the minute on that `hours` names.
    let series = |hours: &[(i64, &str)]| {
        let of = |(minute, value): &(i64, &str)| {
            let at = move |n: i64| json!([(start + minute * 60 + n * 300) as f64 + 0.25, value]);
            (0..12).map(at).collect::<Vec<_>>()
        };
        json!({"values": hours.iter().flat_map(of).collect::<Vec<_>>()})
    };
    let body = |step: Value, cpu: Value, out: Value| {
        json!({"metrics": {
            "start": "2026-12-20T14:00:00Z", "end": "2026-12-21T14:00:00Z", "step": step,
            "time_series": {"cpu": cpu, "network.0.bandwidth.out": out,
                            "network.0.pps.out": {"values": [[start, "text of later"]]}},
        }})
    };
    let load = |step: Value, cpu: Value, out: Value| {
        answer(200, "", body(step, cpu, out).to_string().as_bytes())
    };
    let step = || json!(300);
    let hour = |n: i64, cores, sent_bytes| LoadHour {
        start: from + time::Duration::hours(n),
        cores,
        sent_bytes,
    };
    let one = || series(&[(0, "150")]);
    let steady = || series(&[(0, "10"), (60, "10"), (120, "10")]);
    let bare = |time_series: Value| {
        let mut body = body(step(), Value::Null, Value::Null);
        body["metrics"]["time_series"] = time_series;
        answer(200, "", body.to_string().as_bytes())
    };
    let cases = [
        (
            "two hours, 1.5 cores and then none busy, 10 bytes a second",
            load(step(), series(&[(0, "150"), (60, "0")]), steady()),
            Ok(vec![hour(0, 1.5, 36_000.0), hour(1, 0.0, 36_000.0)]),
        ),
        (
            "an hour of NaN between two",
            load(
                step(),
                series(&[(0, "50"), (60, "NaN"), (120, "50")]),
                steady(),
            ),
            Ok(vec![hour(0, 0.5, 36_000.0), hour(2, 0.5, 36_000.0)]),
        ),
        (
            "half an hour, which is enough",
            load(step(), series(&[(30, "50")]), steady()),
            Ok(vec![hour(0, 0.5, 36_000.0), hour(1, 0.5, 36_000.0)]),
        ),
        (
            "less than half an hour",
            load(step(), series(&[(35, "50")]), steady()),
            Ok(vec![hour(1, 0.5, 36_000.0)]),
        ),
        (
            "a processor without the traffic of its hour",
            load(
                step(),
                series(&[(0, "50"), (60, "50")]),
                series(&[(60, "10")]),
            ),
            Ok(vec![hour(1, 0.5, 36_000.0)]),
        ),
        (
            "a sample at the end of the day",
            load(
                json!(3600),
                series(&[(24 * 60, "50")]),
                series(&[(24 * 60, "10")]),
            ),
            Ok(vec![]),
        ),
        (
            "only NaN",
            load(step(), series(&[(0, "NaN")]), one()),
            Ok(vec![]),
        ),
        (
            "no sample",
            load(step(), series(&[]), series(&[])),
            Ok(vec![]),
        ),
        ("no series", bare(json!({})), Ok(vec![])),
        ("no series at all", bare(Value::Null), Err(Error::Malformed)),
        (
            "a negative number",
            load(step(), series(&[(0, "-1")]), one()),
            Err(Error::Malformed),
        ),
        (
            "a number past any server",
            load(step(), series(&[(0, "1e9")]), one()),
            Err(Error::Malformed),
        ),
        (
            "text",
            load(step(), series(&[(0, "many")]), one()),
            Err(Error::Malformed),
        ),
        (
            "a number that is not text",
            bare(json!({"cpu": {"values": [[start, 5]]}})),
            Err(Error::Malformed),
        ),
        (
            "a step of 0",
            load(json!(0), one(), one()),
            Err(Error::Malformed),
        ),
        (
            "a step past an hour",
            load(json!(3601), one(), one()),
            Err(Error::Malformed),
        ),
        (
            "too large",
            answer(200, "", &vec![b' '; MAX_METRICS_LEN + 1]),
            Err(Error::TooLarge),
        ),
        ("no such server", answer(404, "", b""), Err(Error::NotFound)),
        (
            "token forbidden",
            answer(403, "", b""),
            Err(Error::Forbidden),
        ),
    ];
    for (label, reply, expected) in cases {
        let (base, served) = stub(vec![reply]).await;
        let server = NonZeroU64::new(4711).unwrap();
        // The same moment in another zone is asked for in UTC.
        let there = from.to_offset(time::macros::offset!(+5:30));
        assert_eq!(client(&base).load(server, there).await, expected, "{label}");
        let head = served.await.unwrap().remove(0);
        let line = "GET /v1/servers/4711/metrics?type=cpu,network&start=2026-12-20T14:00:00Z\
                    &end=2026-12-21T14:00:00Z&step=300 HTTP/1.1\r\n";
        assert!(head.starts_with(line), "{label}: {head}");
    }
}

#[tokio::test]
async fn a_redirect_is_not_followed_so_the_token_stays_with_the_base() {
    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let location = format!(
        "location: http://{}/v1/servers\r\n",
        elsewhere.local_addr().unwrap()
    );
    let (base, _served) = stub(vec![answer(302, &location, b"")]).await;

    assert_eq!(
        client(&base).servers().await,
        Err(Error::UnexpectedStatus(302))
    );
    let reached = elsewhere.accept().map(|_| ());
    assert_eq!(
        reached.map_err(|e| e.kind()),
        Err(std::io::ErrorKind::WouldBlock)
    );
}

#[test]
fn the_token_prints_in_no_debug() {
    let shown = format!("{:?}", client("http://127.0.0.1:9/v1"));
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("Token(<redacted>)"), "{shown}");
}

#[test]
fn plain_http_reaches_only_the_loopback_address() {
    for (base, allowed) in [
        ("http://127.0.0.1:8080/v1", true),
        ("http://[::1]:8080/v1", true),
        ("https://api.example.test/v1", true),
        ("http://localhost:8080/v1", false),
        ("http://api.example.test/v1", false),
        ("http://127.0.0.2/v1", false),
        ("ftp://api.example.test/v1", false),
        ("https://user@api.example.test/v1", false),
        ("https://api.example.test/v1?x=1", false),
        ("https://api.example.test/v1#x", false),
    ] {
        let built = Hetzner::with_base(base, Token::new(SECRET).unwrap());
        assert_eq!(built.is_ok(), allowed, "{base}");
    }
}

#[tokio::test]
async fn tls_offers_the_hybrid_group_first_and_refuses_a_root_it_does_not_hold() {
    use tokio_rustls::LazyConfigAcceptor;
    let key = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![key.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("https://{}/v1", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let start = LazyConfigAcceptor::new(rustls::server::Acceptor::default(), socket)
            .await
            .unwrap();
        let groups = start.client_hello().named_groups().map(<[_]>::to_vec);
        let handshake = start.into_stream(Arc::new(config)).await;
        (groups, handshake.is_ok())
    });

    assert_eq!(client(&base).servers().await, Err(Error::Tls));
    let (groups, completed) = served.await.unwrap();
    assert_eq!(
        groups.unwrap().first(),
        Some(&rustls::NamedGroup::X25519MLKEM768)
    );
    assert!(
        !completed,
        "the client finished a handshake with a certificate it cannot trust"
    );
}
