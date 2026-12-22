//! The work of a search in the order `handle`: how much it reads when the
//! handles that match all sort last.

use sqlx::{AssertSqlSafe, PgPool};

use super::common::Site;
use crate::store::HANDLE_ORDER_SQL;

#[sqlx::test(migrations = false)]
async fn a_prefix_at_the_end_of_the_alphabet_reads_only_its_page(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut conn = site
        .pool
        .acquire()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // 20,000 profiles with the 5,000 that match at the end. Postgres
    // estimates a word prefix well only with 100 common words or more.
    sqlx::raw_sql(AssertSqlSafe(format!(
        "CREATE TEMP TABLE made AS
             SELECT n, decode(md5(n::text), 'hex') AS account,
                    CASE WHEN n % 4 = 0 THEN 'zz' ELSE 'aa' END || n AS handle
             FROM generate_series(1, 20000) AS n;
         INSERT INTO profiles.accounts (account) SELECT account FROM made;
         INSERT INTO profiles.handles (handle, account) SELECT handle, account FROM made;
         INSERT INTO profiles.profiles (account, handle, display_name, created_at, updated_at)
             SELECT account, handle, 'name' || translate((n % 300)::text, '0123456789', 'abcdefghij'),
                    1, 1 FROM made;
         ANALYZE profiles.profiles;
         SET plan_cache_mode = force_custom_plan;
         PREPARE search (text, text, bigint, text) AS {HANDLE_ORDER_SQL}"
    )))
    .execute(&mut *conn)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS, SUMMARY OFF) EXECUTE search('zz', '''zz'':*', 21, NULL)",
    )
    .persistent(false)
    .fetch_all(&mut *conn)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let plan = plan.join("\n");
    assert!(plan.contains("profiles_handle_pattern"), "{plan}");
    assert!(!plan.contains("Rows Removed by Filter"), "{plan}");
}
