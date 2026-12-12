//! The work of a feed page: how many rows of `posts.posts` the page
//! queries read, on a hub with many accounts and long histories. Each test
//! fills the table by SQL, so it runs in a moment, and reads the numbers
//! from `EXPLAIN (ANALYZE, BUFFERS)`, under a custom and a generic plan:
//! the module's statements are prepared and cached, so Postgres may plan
//! them once for all parameter values.

use serde_json::Value;
// Every statement built here is made of the module's constant queries and
// numbers the test chooses, so none needs a bind parameter.
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, PgPool, Row};

use super::common::{START, Site};
use crate::store::{NEW_PAGE_SQL, PAGE_SQL};

/// The hub's table, filled with `posts` posts of the first `active`
/// accounts, one account after the other in turn, numbered and timed in
/// the order of `n`. The other accounts have no posts.
async fn fill(pool: &PgPool, active: u32, posts: u64) {
    let sql = format!(
        "INSERT INTO posts.media_keys (key_id, verifying_key, first_used_at)
         VALUES (decode(repeat('11', 32), 'hex'), '\\x00', 0);
         INSERT INTO posts.posts (
             post_id, account, received_at, published_at, seq,
             envelope, signer_key_id, record, media_key_id,
             request_key_id, request_signature, request_method, request_path,
             request_query, request_body_hash, request_body)
         SELECT '\\x1e'::bytea || sha256(int8send(n)),
                int4send((n % {active})::int) || decode(repeat('00', 12), 'hex'),
                {START} + n, {START} + n, n,
                '\\x00', decode(repeat('22', 32), 'hex'), '\\x00',
                decode(repeat('11', 32), 'hex'),
                decode(repeat('22', 32), 'hex'), '\\x00', 'PUT', '/posts/x', '',
                decode(repeat('33', 32), 'hex'), '\\x00'
         FROM generate_series(1::bigint, {posts}) AS n;
         UPDATE posts.publication_counter SET value = {posts};
         ANALYZE posts.posts;"
    );
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// The id of account `a` as `fill` writes it, as a Postgres array element.
fn account_element(a: u32) -> String {
    let mut bytes = a.to_be_bytes().to_vec();
    bytes.extend([0; 12]);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"\\\\x{hex}\"")
}

/// The arguments of one batch: the first `followed` accounts, a first
/// page, the walk's bounds and the batch size. A `seq_above` of 0 is a
/// batch of `PAGE_SQL`, which has no lower bound.
struct Batch {
    followed: u32,
    seq_above: u64,
    seq_at_most: u64,
    rows: u32,
}

impl Batch {
    fn arguments(&self) -> String {
        let accounts: Vec<String> = (0..self.followed).map(account_element).collect();
        let lower = if self.seq_above == 0 {
            String::new()
        } else {
            format!("{}, ", self.seq_above)
        };
        format!(
            "'{{{}}}', {}, '\\x{}', {lower}{}, {}",
            accounts.join(","),
            i64::MAX,
            "ff".repeat(33),
            self.seq_at_most,
            self.rows,
        )
    }
}

/// The rows of `EXPLAIN (ANALYZE, BUFFERS)` of `sql` run with `batch`,
/// in `format`, with the plan cache mode `mode`.
async fn explain(pool: &PgPool, sql: &str, batch: &Batch, mode: &str, format: &str) -> Vec<PgRow> {
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let conn: &mut PgConnection = &mut conn;
    let types = if batch.seq_above == 0 {
        "bytea[], bigint, bytea, bigint, bigint"
    } else {
        "bytea[], bigint, bytea, bigint, bigint, bigint"
    };
    sqlx::raw_sql(AssertSqlSafe(format!(
        "SET plan_cache_mode = {mode};
         PREPARE page ({types}) AS {sql}"
    )))
    .execute(&mut *conn)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let query = format!(
        "EXPLAIN (ANALYZE, BUFFERS, FORMAT {format}) EXECUTE page({})",
        batch.arguments()
    );
    let rows = sqlx::query(AssertSqlSafe(query))
        .persistent(false)
        .fetch_all(&mut *conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql("DEALLOCATE page; RESET plan_cache_mode;")
        .execute(&mut *conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    rows
}

/// The text plan of `sql` run with `batch`.
async fn text_plan(pool: &PgPool, sql: &str, batch: &Batch, mode: &str) -> String {
    let lines: Vec<String> = explain(pool, sql, batch, mode, "TEXT")
        .await
        .iter()
        .map(|row| row.get(0))
        .collect();
    lines.join("\n")
}

/// What a plan did with `posts.posts`.
#[derive(Debug, Default)]
struct Reads {
    /// Rows the scans of the table returned or filtered out, over all
    /// loops.
    rows: f64,
    /// The indexes the scans used.
    indexes: Vec<String>,
    /// Scans that read the table without an index.
    other_scans: Vec<String>,
}

fn number(node: &Value, key: &str) -> f64 {
    node.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn collect(node: &Value, reads: &mut Reads) {
    if node.get("Relation Name").and_then(Value::as_str) == Some("posts") {
        let kind = node["Node Type"].as_str().unwrap_or("").to_owned();
        match node.get("Index Name").and_then(Value::as_str) {
            Some(index) if kind.starts_with("Index") => reads.indexes.push(index.to_owned()),
            _ => reads.other_scans.push(kind),
        }
        let per_loop = number(node, "Actual Rows")
            + number(node, "Rows Removed by Filter")
            + number(node, "Rows Removed by Index Recheck");
        reads.rows += per_loop * number(node, "Actual Loops");
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        collect(child, reads);
    }
}

async fn reads(pool: &PgPool, sql: &str, batch: &Batch, mode: &str) -> Reads {
    let rows = explain(pool, sql, batch, mode, "JSON").await;
    let plan: Value = rows
        .first()
        .map(|row| row.get(0))
        .unwrap_or_else(|| panic!("no plan"));
    let mut reads = Reads::default();
    collect(&plan[0]["Plan"], &mut reads);
    reads
}

const MODES: [&str; 2] = ["force_custom_plan", "force_generic_plan"];

#[sqlx::test(migrations = false)]
async fn a_feed_page_reads_at_most_a_batch_per_followed_account(pool: PgPool) {
    Site::start(pool.clone()).await;
    // 400 accounts with 100 posts each, and 200 more without posts.
    let (active, history) = (400, 100);
    fill(&pool, active, u64::from(active) * history).await;
    let batch = Batch {
        followed: 600,
        seq_above: 0,
        seq_at_most: u64::from(active) * history,
        rows: 21,
    };
    for mode in MODES {
        let reads = reads(&pool, PAGE_SQL, &batch, mode).await;
        assert!(reads.other_scans.is_empty(), "{mode}: {reads:?}");
        assert!(
            reads
                .indexes
                .iter()
                .all(|index| index == "posts_by_account"),
            "{mode}: {reads:?}"
        );
        // At most one batch for each account with posts, out of 40000.
        let bound = f64::from(active) * f64::from(batch.rows);
        assert!(reads.rows <= bound, "{mode}: read {} > {bound}", reads.rows);
    }
}

#[sqlx::test(migrations = false)]
async fn a_walk_of_new_posts_reads_the_new_posts_only(pool: PgPool) {
    Site::start(pool.clone()).await;
    let (active, history) = (400, 100);
    let total = u64::from(active) * history;
    fill(&pool, active, total).await;
    // 30 posts are new, of 30 accounts.
    let new = 30;
    let batch = Batch {
        followed: 600,
        seq_above: total - new,
        seq_at_most: total,
        rows: 21,
    };
    for mode in MODES {
        let reads = reads(&pool, NEW_PAGE_SQL, &batch, mode).await;
        assert!(reads.other_scans.is_empty(), "{mode}: {reads:?}");
        assert!(
            reads
                .indexes
                .iter()
                .all(|index| index == "posts_by_account_seq"),
            "{mode}: {reads:?}"
        );
        assert!(
            reads.rows <= new as f64,
            "{mode}: read {} > {new}",
            reads.rows
        );
    }
}

/// The plans for 5000 followed accounts, the most the social module lets
/// an account follow, with 100 posts each. Run it with
/// `cargo test -p ws-posts -- --ignored --nocapture five_thousand`.
#[sqlx::test(migrations = false)]
#[ignore = "fills 500000 rows; prints plans for the documentation"]
async fn five_thousand_followed_accounts(pool: PgPool) {
    Site::start(pool.clone()).await;
    let (active, history) = (5000, 100);
    let total = u64::from(active) * history;
    fill(&pool, active, total).await;
    let older = Batch {
        followed: 5000,
        seq_above: 0,
        seq_at_most: total,
        rows: 21,
    };
    let new = Batch {
        followed: 5000,
        seq_above: total - 30,
        seq_at_most: total,
        rows: 21,
    };
    for mode in MODES {
        for (name, sql, batch) in [("page", PAGE_SQL, &older), ("new", NEW_PAGE_SQL, &new)] {
            let text = text_plan(&pool, sql, batch, mode).await;
            println!("--- {name}, {mode}\n{text}\n");
        }
    }
}
