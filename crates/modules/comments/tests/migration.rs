//! The migrations of the hidden and the withheld state run on a table
//! that holds comments in every state of the first migration, and keep
//! them.

use sqlx::PgPool;
use ws_comments::Comments;
use ws_core::Module;

/// One comment in each state of the first migration, with the columns each
/// state requires.
const EVERY_STATE: &str = r"
WITH kinds (n, state, reason, position) AS (VALUES
    (1, 'waiting', NULL::text, NULL::bigint),
    (2, 'published', NULL, 1),
    (3, 'rephrase', 'mockery', NULL),
    (4, 'held', 'threat', NULL),
    (5, 'unreviewable', NULL, NULL),
    (6, 'deleted', NULL, NULL))
INSERT INTO comments.comments (comment_id, account, post_id, post_account, state,
    received_at, envelope, signer_key_id, record, media_key_id, reason, position,
    published_at)
SELECT decode(repeat(lpad(n::text, 2, '0'), 33), 'hex'), decode(repeat('aa', 16), 'hex'),
    decode(repeat('bb', 33), 'hex'), decode(repeat('cc', 16), 'hex'), state, 100,
    CASE WHEN state <> 'deleted' THEN '\x00'::bytea END,
    CASE WHEN state <> 'deleted' THEN decode(repeat('dd', 32), 'hex') END,
    CASE WHEN state <> 'deleted' THEN '\x00'::bytea END,
    CASE WHEN state <> 'deleted' THEN decode(repeat('ee', 32), 'hex') END,
    reason, position, CASE WHEN position IS NOT NULL THEN 101 END
FROM kinds";

async fn states(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT state FROM comments.comments ORDER BY comment_id")
        .fetch_all(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn the_hidden_and_withheld_states_migrate_comments_in_every_state(pool: PgPool) {
    let migrations = Comments::new().migrations();
    ws_core::migrate(&pool, "comments", migrations.get(..1).unwrap_or_default())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql(EVERY_STATE)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let before = states(&pool).await;

    let applied = ws_core::migrate(&pool, "comments", &migrations)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(applied, [2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    assert_eq!(states(&pool).await, before);
    // A published comment can be hidden; a comment never published cannot,
    // as it has no position.
    let hide = |state: &'static str| {
        sqlx::query("UPDATE comments.comments SET state = 'hidden' WHERE state = $1")
            .bind(state)
            .execute(&pool)
    };
    assert!(hide("published").await.is_ok());
    assert!(hide("waiting").await.is_err());
}
