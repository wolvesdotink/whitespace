//! The search of every column of every table for needles, which the
//! deletion test and the metering test use: what a test expects gone, or
//! never stored, must be found nowhere.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::PgPool;

use super::devices::hex;

/// Every column of every table outside the system schemas, as a quoted
/// table name and a quoted column name.
pub async fn every_column(pool: &PgPool) -> Vec<(String, String, String)> {
    sqlx::query_as(
        "SELECT c.table_schema || '.' || c.table_name,
                quote_ident(c.table_schema) || '.' || quote_ident(c.table_name),
                quote_ident(c.column_name)
         FROM information_schema.columns c
         JOIN information_schema.tables t
           ON t.table_schema = c.table_schema AND t.table_name = c.table_name
         WHERE t.table_type = 'BASE TABLE'
           AND c.table_schema NOT IN ('pg_catalog', 'information_schema')
           AND c.table_schema NOT LIKE 'pg\\_%'
         ORDER BY 1, c.ordinal_position",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// The parts of the base64url form of `bytes` that do not depend on what
/// comes before or after them, for each of the three offsets `bytes` can
/// start at in a longer encoded value.
pub fn base64_forms(bytes: &[u8]) -> Vec<String> {
    (0..3)
        .map(|offset| {
            let mut padded = vec![0u8; offset];
            padded.extend_from_slice(bytes);
            let encoded = URL_SAFE_NO_PAD.encode(&padded);
            let first = (offset * 8).div_ceil(6);
            let end = padded.len() * 8 / 6;
            encoded[first..end].to_owned()
        })
        .collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Where each needle occurs: for every column, the names of the needles
/// some row of it holds in its text form. A `bytea` column reads as hex
/// in its text form, so a needle in hex finds bytes anywhere in it, also
/// inside an envelope. A needle of bytes is also searched in base64url, at
/// each of the three offsets, as in a request header. Text stored as
/// bytes, such as that header in a `bytea` column, reads as the hex of its
/// characters, so every form is also searched as that hex.
pub async fn scan(
    pool: &PgPool,
    needles: &BTreeMap<String, String>,
) -> BTreeMap<String, BTreeSet<String>> {
    let columns = every_column(pool).await;
    assert!(
        columns.iter().any(|(name, _, _)| name == "posts.posts"),
        "the scan sees the module schemas"
    );
    let mut names = Vec::new();
    let mut values = Vec::new();
    for (name, value) in needles {
        let mut forms = vec![value.clone()];
        if let Some(bytes) = unhex(value) {
            forms.extend(base64_forms(&bytes));
        }
        for form in forms {
            names.extend([name.clone(), name.clone()]);
            values.extend([hex(form.as_bytes()), form]);
        }
    }
    let mut found = BTreeMap::new();
    // One query for each table: the columns of a table are next to each other.
    for of_table in columns.chunk_by(|a, b| a.1 == b.1) {
        let Some((name, table, _)) = of_table.first() else {
            continue;
        };
        let values_of_row: Vec<String> = of_table
            .iter()
            .map(|(_, _, column)| {
                let label = column.trim_matches('"').replace('\'', "''");
                format!("('{label}', t.{column}::text)")
            })
            .collect();
        let sql = format!(
            "SELECT c.label, array_agg(DISTINCT n.name ORDER BY n.name)
             FROM {table} AS t
             CROSS JOIN LATERAL (VALUES {}) AS c (label, held)
             JOIN unnest($1::text[], $2::text[]) AS n (name, value)
               ON position(n.value IN c.held) > 0
             GROUP BY c.label",
            values_of_row.join(", ")
        );
        let hits: Vec<(String, Vec<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(&names)
            .bind(&values)
            .fetch_all(pool)
            .await
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        for (column, needles) in hits {
            found.insert(format!("{name}.{column}"), needles.into_iter().collect());
        }
    }
    found
}

pub fn places(entries: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    entries
        .iter()
        .map(|(place, names)| {
            (
                (*place).to_owned(),
                names.iter().map(|name| (*name).to_owned()).collect(),
            )
        })
        .collect()
}
