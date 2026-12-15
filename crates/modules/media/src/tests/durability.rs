//! The writing transactions of the media store commit synchronously even
//! when the session default says otherwise, because a write that records
//! a decisive hub time must be durable before the hub acts on it.

use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};

use crate::store;

#[sqlx::test(migrations = false)]
async fn writes_commit_synchronously_under_a_session_default_of_off(pool: PgPool) {
    let options = pool.connect_options().as_ref().clone();
    let off = PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET synchronous_commit TO off").await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let session: String = sqlx::query_scalar("SHOW synchronous_commit")
        .fetch_one(&off)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(session, "off");

    let mut tx = store::begin(&off)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    let (commit, isolation): (String, String) = sqlx::query_as(
        "SELECT current_setting('synchronous_commit'), current_setting('transaction_isolation')",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        (commit.as_str(), isolation.as_str()),
        ("on", "read committed")
    );
    tx.rollback().await.unwrap_or_else(|err| panic!("{err}"));
}
