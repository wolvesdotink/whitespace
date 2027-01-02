//! The work of a feed page: how many rows of `posts.posts` the page query
//! reads, on a hub with many accounts and long histories. Each test fills
//! the table by SQL, so it runs in a moment, and reads the numbers from
//! `EXPLAIN (ANALYZE, BUFFERS)`, under a custom and a generic plan: the
//! module's statements are prepared and cached, so Postgres may plan them
//! once for all parameter values.
//!
//! A page runs [`PAGE_SQL`] with the followed accounts and pages, a place and
//! a batch size, and nothing else. `since` never reaches the store: it only
//! decides what the answer says about the posts of a page. So a refresh
//! with `since=1` runs exactly the query of a first page, and the first
//! page case below covers it. A page of a place runs [`AREA_SQL`] with that
//! place and those inside it.

use serde_json::Value;
// Every statement built here is made of the module's constant queries and
// numbers the test chooses, so none needs a bind parameter.
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, PgPool, Row};
use ws_core::Area;

use super::common::{START, Site};
use crate::store::{AREA_SQL, PAGE_SQL, begin_page};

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

/// Attaches every `every`th post of an account to an organisation and a
/// project of its own.
async fn attach(pool: &PgPool, every: u32) {
    let sql = format!(
        "UPDATE posts.posts SET organisation = set_byte(account, 15, {ORGANISATION}),
             project = set_byte(account, 15, {PROJECT}) WHERE seq % {every} = 0;
         ANALYZE posts.posts"
    );
    let attached = sqlx::raw_sql(AssertSqlSafe(sql)).execute(pool).await;
    attached.unwrap_or_else(|err| panic!("{err}"));
}

/// The last byte of the id of a person, and of an organisation and a project
/// that `attach` makes for them.
const PERSON: u8 = 0;
const ORGANISATION: u8 = 1;
const PROJECT: u8 = 2;

/// The ids of the first `count` accounts as `fill` writes them, or of the
/// pages that `attach` makes for them, as a Postgres array.
fn ids(count: u32, kind: u8) -> String {
    let ids: Vec<String> = (0..count).map(|a| element(a, kind)).collect();
    format!("'{{{}}}'", ids.join(","))
}

fn element(a: u32, kind: u8) -> String {
    let mut bytes = a.to_be_bytes().to_vec();
    bytes.extend([0; 11]);
    bytes.push(kind);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"\\\\x{hex}\"")
}

/// The arguments of one batch: the first `followed` accounts, the
/// organisations and the projects of the first `pages`, the place `below` and
/// the batch size.
struct Batch {
    followed: u32,
    pages: u32,
    below: u64,
    rows: u32,
}

/// A statement with the types and the values of its parameters.
struct Statement {
    sql: &'static str,
    types: &'static str,
    arguments: String,
}

impl Batch {
    fn page(&self) -> Statement {
        let arguments = format!(
            "{}, {}, {}, {}, {}",
            ids(self.followed, PERSON),
            self.below,
            self.rows,
            ids(self.pages, ORGANISATION),
            ids(self.pages, PROJECT),
        );
        Statement {
            sql: PAGE_SQL,
            types: "bytea[], bigint, bigint, bytea[], bytea[]",
            arguments,
        }
    }

    /// The most rows the batch may read: one batch per followed account and
    /// page, and the posts of the one that they make.
    fn bound(&self) -> f64 {
        f64::from(self.followed + 2 * self.pages + 1) * f64::from(self.rows)
    }
}

/// A first page, without a cursor.
const TOP: u64 = i64::MAX.unsigned_abs();

/// The rows of `EXPLAIN (ANALYZE, BUFFERS)` of the `statement`,
/// in `format`, with the plan cache mode `mode`, in a transaction that
/// the store's `begin_page` opens, as for every list page.
async fn explain(pool: &PgPool, statement: &Statement, mode: &str, format: &str) -> Vec<PgRow> {
    let Statement {
        sql,
        types,
        arguments,
    } = statement;
    let mut tx = begin_page(pool)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    let conn: &mut PgConnection = &mut tx;
    sqlx::raw_sql(AssertSqlSafe(format!(
        "SET LOCAL plan_cache_mode = {mode};
         PREPARE page ({types}) AS {sql}"
    )))
    .execute(&mut *conn)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let query = format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT {format}) EXECUTE page({arguments})");
    let rows = sqlx::query(AssertSqlSafe(query))
        .persistent(false)
        .fetch_all(&mut *conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql("DEALLOCATE page")
        .execute(&mut *conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    rows
}

/// What a plan did with `posts.posts`.
#[derive(Debug, Default)]
struct Reads {
    /// Rows the scans of the table returned or filtered out, over all
    /// loops.
    rows: f64,
    /// The indexes the scans used, and whether a scan read its index alone.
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
            Some(index) if kind == "Index Only Scan" => {
                reads.indexes.push(format!("{index} alone"));
            }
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

async fn reads(pool: &PgPool, statement: &Statement, mode: &str) -> Reads {
    let rows = explain(pool, statement, mode, "JSON").await;
    let plan: Value = rows
        .first()
        .map(|row| row.get(0))
        .unwrap_or_else(|| panic!("no plan"));
    let mut reads = Reads::default();
    collect(&plan[0]["Plan"], &mut reads);
    reads
}

const MODES: [&str; 2] = ["force_custom_plan", "force_generic_plan"];

/// Checks that a page reads `batch` through the index of each kind of source
/// only, the timelines without a look at a post, and at most one batch per
/// followed account and page and then the posts of one, under both plans.
async fn assert_bounded(pool: &PgPool, name: &str, batch: &Batch) {
    for mode in MODES {
        let reads = reads(pool, &batch.page(), mode).await;
        assert!(reads.other_scans.is_empty(), "{name}, {mode}: {reads:?}");
        assert_eq!(
            reads.indexes,
            [
                "posts_by_timeline_seq alone",
                "posts_by_organisation_seq",
                "posts_by_project_seq",
                "posts_seq_unique",
            ],
            "{name}, {mode}"
        );
        assert!(
            reads.rows <= batch.bound(),
            "{name}, {mode}: read {} > {}",
            reads.rows,
            batch.bound()
        );
    }
}

#[sqlx::test(migrations = false)]
async fn a_feed_page_reads_at_most_a_batch_per_followed_account_and_page(pool: PgPool) {
    Site::start(pool.clone()).await;
    // 200 accounts with 100 posts each, and 100 more without posts.
    let (active, history) = (200, 100);
    let total = u64::from(active) * history;
    fill(&pool, active, total).await;
    let cases = [
        // A first page, which is also every refresh, `since=1` included.
        ("first page", TOP, 21),
        // A continuation near the top, and one deep in history, where
        // each account has 10 posts left.
        ("continuation", total - 50, 21),
        ("deep continuation", u64::from(active) * 10, 21),
        // Below every post.
        ("bottom", 1, 21),
        // The largest batch a page asks for, after many withheld rows.
        ("largest batch", TOP, 1024),
    ];
    // Nothing on pages, a few posts, and every post.
    for every in [None, Some(99), Some(1)] {
        if let Some(every) = every {
            attach(&pool, every).await;
        }
        for (name, below, rows) in cases {
            let batch = Batch {
                followed: 300,
                pages: 100,
                below,
                rows,
            };
            assert_bounded(&pool, &format!("{name}, {every:?}"), &batch).await;
        }
    }
    // An author who keeps every post off the timeline, among many who keep none.
    let off = "UPDATE posts.posts SET on_timeline = false WHERE account = set_byte(account, 3, 7)";
    let off = sqlx::query(off).execute(&pool).await;
    off.unwrap_or_else(|err| panic!("{err}"));
    let batch = Batch {
        followed: 8,
        pages: 0,
        below: TOP,
        rows: 21,
    };
    assert_bounded(&pool, "off the timeline", &batch).await;
}

/// Germany, the country with the most places in the list, with a post in two
/// about one of them and the others about France.
#[sqlx::test(migrations = false)]
async fn a_page_of_a_country_reads_at_most_a_batch_for_each_place_inside_it(pool: PgPool) {
    Site::start(pool.clone()).await;
    let total = 40_000;
    fill(&pool, 400, total).await;
    let germany = Area::from_id("de").unwrap_or_else(|| panic!("no Germany"));
    let places: Vec<&str> = germany.with_all_inside().map(Area::id).collect();
    let places_sql = format!("'{{{}}}'", places.join(","));
    let count = places.len();
    let about = format!(
        "UPDATE posts.posts SET area = CASE WHEN seq % 2 = 0
             THEN ({places_sql}::text[])[1 + seq / 2 % {count}] ELSE 'fr' END;
         ANALYZE posts.posts"
    );
    let about = sqlx::raw_sql(AssertSqlSafe(about)).execute(&pool).await;
    about.unwrap_or_else(|err| panic!("{err}"));
    for (below, rows) in [(TOP, 21), (total / 2, 21), (1, 21), (TOP, 1024)] {
        let statement = Statement {
            sql: AREA_SQL,
            types: "text[], bigint, bigint",
            arguments: format!("{places_sql}, {below}, {rows}"),
        };
        for mode in MODES {
            let reads = reads(&pool, &statement, mode).await;
            assert!(reads.other_scans.is_empty(), "{below}, {mode}: {reads:?}");
            assert_eq!(reads.indexes, ["posts_by_area_seq"], "{below}, {mode}");
            let bound = f64::from(rows) * f64::from(u32::try_from(count).unwrap_or(0));
            assert!(reads.rows <= bound, "{below}, {mode}: {reads:?}");
        }
    }
}
