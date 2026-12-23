//! The work of a search in both orders: how much it reads for a word that no
//! name has, when the handles that match all sort last, and at the end.

use sqlx::{AssertSqlSafe, PgPool};

use super::common::Site;
use crate::store::{HANDLE_ORDER_SQL, NEWEST_ORDER_SQL};

#[sqlx::test(migrations = false)]
async fn a_search_reads_few_profiles_that_do_not_match(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut conn = site
        .pool
        .acquire()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // 20,000 profiles with the 5,000 whose handle matches at the end. No two
    // names share a word, so Postgres cannot tell how many hold one.
    sqlx::raw_sql(AssertSqlSafe(format!(
        "CREATE TEMP TABLE made AS
             SELECT n, decode(md5(n::text), 'hex') AS account,
                    CASE WHEN n % 4 = 0 THEN 'zz' ELSE 'aa' END || n AS handle
             FROM generate_series(1, 20000) AS n;
         INSERT INTO profiles.accounts (account) SELECT account FROM made;
         INSERT INTO profiles.handles (handle, account) SELECT handle, account FROM made;
         INSERT INTO profiles.profiles (account, handle, display_name, created_at, updated_at)
             SELECT account, handle, 'n' || translate(md5(n::text), '0123456789', 'ghijklmnop'),
                    1, 1 FROM made;
         ANALYZE profiles.profiles;
         SET plan_cache_mode = force_custom_plan;
         PREPARE handle (text, text, bigint, text) AS {HANDLE_ORDER_SQL};
         PREPARE newest (text, text, bigint, bigint, bytea) AS {NEWEST_ORDER_SQL}"
    )))
    .execute(&mut *conn)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let last = "'n' || translate(md5('20000'), '0123456789', 'ghijklmnop')";
    for (search, found) in [
        ("handle('zz', '''zz'':*', 21, NULL)", "rows=21"),
        ("newest('zz', '''zz'':*', 21, NULL, NULL)", "rows=21"),
        (&format!("handle('', {last}, 21, NULL)"), "rows=1"),
        // Every name matches, and none follows the cursor.
        ("handle('', '''n'':*', 21, 'zzz')", "rows=0"),
        ("newest('', '''n'':*', 21, 0, '')", "rows=0"),
    ] {
        let explain = format!("EXPLAIN (ANALYZE, SUMMARY OFF) EXECUTE {search}");
        let plan: Vec<String> = sqlx::query_scalar(AssertSqlSafe(explain))
            .persistent(false)
            .fetch_all(&mut *conn)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let page = plan[0].split("actual").nth(1);
        assert!(page.is_some_and(|page| page.contains(found)), "{plan:#?}");
        let plan = plan.join("\n");
        let removed = plan.split("Rows Removed by Filter: ").skip(1);
        let most = removed.filter_map(|rest| rest.lines().next()?.trim().parse::<u64>().ok());
        assert!(most.max().unwrap_or(0) <= 1000, "{plan}");
    }
}
