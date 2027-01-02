//! What the app asks about the authors of a page costs the hub the same
//! number of statements, however many authors there are, and what a signature
//! costs. A test binary of its own, because it counts the statements that the
//! hub logs.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex, Once, PoisonError};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::devices::{Setup, hex};
use common::get;
use sqlx::PgPool;
use tracing::instrument::WithSubscriber;

/// Counts the statements among the log lines that are written to it.
#[derive(Clone, Default)]
struct Statements(Arc<Mutex<usize>>);

impl Write for Statements {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        if String::from_utf8_lossy(line).contains("sqlx::query") {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Makes every thread of this binary listen to the log, before its first
/// statement. Otherwise a test that counts nothing can be the first to ask
/// whether anybody wants such a line, and `tracing` keeps its no for the test
/// that counts.
fn listen_everywhere() {
    static LISTENING: Once = Once::new();
    LISTENING.call_once(|| {
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(std::io::sink)
            .init();
    });
}

/// How many statements the hub runs for `request`, which it answers with
/// `status`.
async fn statements(setup: &Setup, request: Request<Body>, status: StatusCode) -> usize {
    let counted = Statements::default();
    let writer = counted.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let answer = setup.send(request).with_subscriber(subscriber).await;
    assert_eq!(answer.status, status, "{:?}", answer.body);
    *counted.0.lock().unwrap_or_else(PoisonError::into_inner)
}

#[sqlx::test(migrations = false)]
async fn the_authors_of_a_page_take_as_many_statements_as_one_author(pool: PgPool) {
    listen_everywhere();
    let setup = Setup::start(pool).await;
    let mut accounts = Vec::new();
    for n in 0..6 {
        let device = setup.device().await;
        let profile = format!(r#"{{"handle":"author{n}","display_name":"Author {n}"}}"#);
        let saved = setup.signed(&device, "PUT", "/profiles/me", &profile);
        assert_eq!(setup.send(saved).await.status, StatusCode::CREATED);
        accounts.push(hex(device.account.as_bytes()));
    }
    let (one, many) = accounts.split_at(1);
    // The first read of the root keys signs the statements that the second finds.
    for (route, at_most) in [
        ("/directory/root-keys", 18),
        ("/directory/root-keys", 8),
        ("/profiles/by-account", 4),
    ] {
        let read = |of: &[String]| get(&format!("{route}?account={}", of.join("&account=")));
        let alone = statements(&setup, read(one), StatusCode::OK).await;
        assert_eq!(
            statements(&setup, read(many), StatusCode::OK).await,
            alone,
            "{route}"
        );
        assert!((1..=at_most).contains(&alone), "{route}: {alone}");
    }
}

/// One statement finds the key and one accepts the request. The route refuses
/// the query before it asks the database anything, so these are all.
#[sqlx::test(migrations = false)]
async fn a_signature_takes_two_statements(pool: PgPool) {
    listen_everywhere();
    let setup = Setup::start(pool).await;
    let device = setup.device().await;
    let request = setup.signed(&device, "GET", "/social/me?unknown=1", "");
    let counted = statements(&setup, request, StatusCode::BAD_REQUEST).await;
    assert_eq!(counted, 2);
}
