//! What each request asks of the database, one after the other: a count that
//! a busy machine does not change, unlike a time.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool, Row as _};
use tokio::sync::{Mutex, MutexGuard};

use crate::Fault;
use crate::hub::Hub;
use crate::person::rehearse;

/// Forgets the statements of this database, and of no other.
const FORGET: &str = "SELECT pg_stat_statements_reset(0, oid) IS NULL
    FROM pg_database WHERE datname = current_database()";

/// The statements since the last reset, with their calls and the pages of
/// 8 KiB they read.
const STATEMENTS: &str = "SELECT query, calls, shared_blks_hit + shared_blks_read
    FROM pg_stat_statements
    WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
        AND query !~ 'pg_stat'";

/// What the requests of one route cost the database together.
#[derive(Default)]
struct Tally {
    requests: i64,
    calls: i64,
    pages: i64,
}

#[derive(Default)]
struct Counted {
    routes: BTreeMap<&'static str, Tally>,
    /// The most pages one call read, by the statement, and the route.
    statements: HashMap<String, (i64, &'static str)>,
}

/// Counts the statements of one request after the other.
pub(crate) struct Statements {
    pool: PgPool,
    counted: Mutex<Counted>,
}

/// A request whose statements are counted. No other begins meanwhile.
pub(crate) struct Counting<'a>(&'a PgPool, MutexGuard<'a, Counted>);

impl Statements {
    pub async fn new(pool: &PgPool) -> Result<Self, Fault> {
        sqlx::raw_sql("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
            .execute(pool)
            .await
            .map_err(needs_role)?;
        Ok(Self {
            pool: pool.clone(),
            counted: Mutex::default(),
        })
    }

    pub async fn begin(&self) -> Result<Counting<'_>, Fault> {
        let counted = self.counted.lock().await;
        let forget = sqlx::query(FORGET).execute(&self.pool).await;
        forget.map_err(needs_role)?;
        Ok(Counting(&self.pool, counted))
    }
}

fn needs_role(fault: sqlx::Error) -> Fault {
    format!("{fault}: docs/load-tests.md says how the hub's role may count").into()
}

impl Counting<'_> {
    pub async fn end(mut self, route: &'static str) -> Result<(), Fault> {
        let statements: Vec<(String, i64, i64)> =
            sqlx::query_as(STATEMENTS).fetch_all(self.0).await?;
        let tally = self.1.routes.entry(route).or_default();
        tally.requests += 1;
        for (_, calls, pages) in &statements {
            tally.calls += calls;
            tally.pages += pages;
        }
        for (text, calls, pages) in statements {
            let most = self.1.statements.entry(text).or_insert((0, route));
            if pages / calls.max(1) > most.0 {
                *most = (pages / calls.max(1), route);
            }
        }
        Ok(())
    }
}

/// The tables of more than a thousand rows that the plan of `statement`
/// reads whole, with their rows, and the plan. `None` for a statement that
/// has no plan.
async fn whole_tables(
    pool: &PgPool,
    statement: &str,
) -> Result<Option<(Vec<String>, String)>, Fault> {
    let explain = |format| format!("EXPLAIN (GENERIC_PLAN, VERBOSE, FORMAT {format}) {statement}");
    // The simple protocol: the parameters stay open.
    let plan = sqlx::raw_sql(AssertSqlSafe(explain("JSON")))
        .fetch_one(pool)
        .await;
    let Ok(plan) = plan else { return Ok(None) };
    let plan: Value = plan.try_get(0)?;
    let mut read = Vec::new();
    scans(&plan, &mut read);
    let rows: Vec<(String, f32)> = sqlx::query_as(
        "SELECT n.nspname || '.' || c.relname, c.reltuples
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname || '.' || c.relname = ANY($1) AND c.relkind = 'r' AND c.reltuples > 1000",
    )
    .bind(&read)
    .fetch_all(pool)
    .await?;
    let named = rows
        .iter()
        .map(|(table, rows)| format!("{table} ({rows} rows)"));
    let text = sqlx::raw_sql(AssertSqlSafe(explain("TEXT")))
        .fetch_all(pool)
        .await?;
    let lines: Result<Vec<String>, _> = text.iter().map(|line| line.try_get(0)).collect();
    Ok(Some((named.collect(), lines?.join("\n"))))
}

/// Adds the tables that `plan` reads with a sequential scan to `read`.
fn scans(plan: &Value, read: &mut Vec<String>) {
    if plan["Node Type"] == "Seq Scan" {
        let named = |part: &str| plan[part].as_str().map(str::to_owned);
        let table = named("Schema").zip(named("Relation Name"));
        read.extend(table.map(|(schema, table)| format!("{schema}.{table}")));
    }
    match plan {
        Value::Array(parts) => parts.iter().for_each(|part| scans(part, read)),
        Value::Object(parts) => parts.values().for_each(|part| scans(part, read)),
        _ => {}
    }
}

/// Has three people do each act once and prints, for each route, the
/// statements and pages of one request, then each plan that reads a whole
/// table of more than a thousand rows.
///
/// What a worker asks of the same database meanwhile counts too: stop it.
///
/// # Errors
///
/// If a request fails, or the database has no `pg_stat_statements`.
pub async fn look(pool: &PgPool, hub: &Arc<Hub>) -> Result<(), Fault> {
    let statements = Statements::new(pool).await?;
    let statements = hub.statements.get_or_init(|| statements);
    rehearse(pool, hub).await?;
    let counted = std::mem::take(&mut *statements.counted.lock().await);
    println!("| Request | Statements | Pages of 8 KiB |\n| --- | ---: | ---: |");
    for (
        route,
        Tally {
            requests,
            calls,
            pages,
        },
    ) in &counted.routes
    {
        println!("| {route} | {} | {} |", calls / requests, pages / requests);
    }
    let mut statements: Vec<_> = counted.statements.into_iter().collect();
    statements.sort_by_key(|(_, (pages, _))| std::cmp::Reverse(*pages));
    let mut unplanned = 0;
    for (text, (pages, route)) in &statements {
        match whole_tables(pool, text).await? {
            Some((tables, plan)) if !tables.is_empty() => println!(
                "\n{route} reads all of {} ({pages} pages):\n{text}\n{plan}",
                tables.join(", ")
            ),
            Some(_) => {}
            None => unplanned += 1,
        }
    }
    println!(
        "\n{} statements, {unplanned} without a plan.",
        statements.len()
    );
    println!("Those that read the most:");
    for (text, (pages, route)) in statements.iter().take(10) {
        println!(
            "{pages} pages, {route}: {}",
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test(migrations = false)]
    async fn a_plan_that_reads_a_whole_table_is_found(pool: PgPool) -> Result<(), Fault> {
        sqlx::raw_sql(
            "CREATE TABLE people AS SELECT n, n AS age FROM generate_series(1, 2000) n;
             CREATE UNIQUE INDEX ON people (n);
             CREATE SCHEMA other; CREATE TABLE other.people AS SELECT * FROM people;
             ANALYZE",
        )
        .execute(&pool)
        .await?;
        for (statement, found) in [
            (
                "SELECT n FROM people WHERE age = $1",
                vec!["public.people (2000 rows)"],
            ),
            ("SELECT age FROM people WHERE n = $1", vec![]),
        ] {
            let (tables, _) = whole_tables(&pool, statement).await?.ok_or("no plan")?;
            assert_eq!(tables, found, "{statement}");
        }
        Ok(())
    }
}
