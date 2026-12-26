//! The architecture test of docs/PLAN.md, "Likes, counts and comments":
//! counts are visible only to the account they belong to, so a profile has
//! none. No table, column, type, field, event member, route or schema of
//! this module may be named like a count.
//!
//! The names come from four places: the database after migrating, the
//! OpenAPI description of the routes, the JSON of each event, and every
//! identifier in the crate's source outside its tests.
//!
//! The SQL in the source's string literals is checked too: no count
//! aggregate and no name in the SQL that looks like a count. See
//! [`sql_counts`] for what that scan sees and what it does not. A count
//! that only decides something inside the module, and never leaves it, is
//! allowed where a comment says so, see [`INTERNAL_COUNT_MARKER`], and
//! is listed in [`ALLOWED_INTERNAL_COUNTS`].

use crate::common;

use std::path::{Path, PathBuf};

use common::{COUNT_WORDS, assert_no_count_keys, is_count_name, json_keys, words};
use serde_json::Value;
use sqlx::PgPool;
use ws_core::Module;
use ws_core::ProfileField;
use ws_profiles::Profiles;
use ws_profiles::events::{ProfileCreated, ProfileDeleted, ProfileUpdated};

#[test]
fn the_check_finds_count_names() {
    for name in [
        "follower_count",
        "followerCount",
        "FollowerCount",
        "likes",
        "post_count",
        "Count",
        "views",
        "total_likes",
        "followers",
        "following",
        "viewers",
    ] {
        assert!(is_count_name(name), "{name}");
    }
    for name in [
        "handle",
        "display_name",
        "accounts",
        "ProfileView",
        "account",
        "discount_code_free",
        "held_until",
        "reached",
    ] {
        // `discount` is one word, not `count`.
        assert!(!is_count_name(name), "{name}");
    }
    assert_eq!(
        words("nextHandle_change.at"),
        ["next", "handle", "change", "at"]
    );
    assert!(COUNT_WORDS.contains(&"count"));
}

#[sqlx::test(migrations = false)]
async fn no_table_or_column_is_named_like_a_count(pool: PgPool) {
    let site = common::Site::start(pool).await;
    let names: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns
         WHERE table_schema = 'profiles'",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        names.iter().any(|(table, _)| table == "profiles"),
        "{names:?}"
    );
    for (table, column) in names {
        assert!(!is_count_name(&table), "table {table}");
        assert!(!is_count_name(&column), "column {table}.{column}");
    }
    let indexes: Vec<String> =
        sqlx::query_scalar("SELECT indexname::text FROM pg_indexes WHERE schemaname = 'profiles'")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    for index in indexes {
        assert!(!is_count_name(&index), "index {index}");
    }
}

/// Every name in an OpenAPI document: object keys at any depth, which
/// covers schema names, property names and response names, plus the
/// segments of each path and the names of parameters.
fn openapi_names(doc: &Value) -> Vec<String> {
    let mut names = Vec::new();
    json_keys(doc, &mut names);
    for path in doc["paths"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(p, _)| p)
    {
        names.extend(
            path.split('/')
                .map(|s| s.trim_matches(['{', '}']).to_owned()),
        );
    }
    fn parameters(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(name)) = map.get("name") {
                    out.push(name.clone());
                }
                map.values().for_each(|v| parameters(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| parameters(v, out)),
            _ => {}
        }
    }
    parameters(doc, &mut names);
    names
}

#[test]
fn no_route_schema_or_member_is_named_like_a_count() {
    let (_, openapi) = Profiles::new().routes().split_for_parts();
    let doc = serde_json::to_value(&openapi).unwrap_or_else(|err| panic!("{err}"));
    let names = openapi_names(&doc);
    assert!(names.iter().any(|name| name == "display_name"), "{names:?}");
    assert!(
        names.iter().any(|name| name == "OwnProfileView"),
        "{names:?}"
    );
    for name in names {
        assert!(!is_count_name(&name), "{name}");
    }
}

#[test]
fn no_event_member_is_named_like_a_count() {
    let id = "ab".repeat(16);
    let all = vec![
        ProfileField::Handle,
        ProfileField::DisplayName,
        ProfileField::Bio,
        ProfileField::Goal,
        ProfileField::Links,
        ProfileField::Title,
        ProfileField::LegalNotice,
        ProfileField::Picture,
    ];
    let events = [
        serde_json::to_value(ProfileCreated {
            account: id.clone(),
            handle: "quill.fern".to_owned(),
            changed: all.clone(),
        }),
        serde_json::to_value(ProfileUpdated {
            account: id.clone(),
            handle: Some("new.fern".to_owned()),
            changed: all,
        }),
        serde_json::to_value(ProfileDeleted { account: id }),
    ];
    for event in events {
        let event = event.unwrap_or_else(|err| panic!("{err}"));
        assert_no_count_keys(&event);
        // The field names in `changed` are names too.
        for name in event["changed"].as_array().into_iter().flatten() {
            assert!(!is_count_name(name.as_str().unwrap_or_default()), "{name}");
        }
    }
}

/// What the scan of Rust source finds: every word token outside comments,
/// string literals and character literals, and every string literal with
/// the line it starts on, counted from 1.
#[derive(Default)]
struct Scan {
    identifiers: Vec<String>,
    literals: Vec<(usize, String)>,
}

fn scan(source: &str) -> Scan {
    // Rust reads CR LF in a source file as LF before anything else, so a
    // backslash before CR LF continues the line like one before LF.
    let chars: Vec<char> = source.replace("\r\n", "\n").chars().collect();
    let mut out = Scan::default();
    let mut i = 0;
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let line_of = |i: usize| {
        chars[..i.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && at(i + 1) == '/') {
                i += 1;
            }
            i += 2;
        } else if c == 'r'
            && (at(i + 1) == '"' || (at(i + 1) == '#' && matches!(at(i + 2), '"' | '#')))
        {
            // A raw string: r"...", r#"..."#, and so on.
            let line = line_of(i);
            let mut hashes = 0;
            i += 1;
            while at(i) == '#' {
                hashes += 1;
                i += 1;
            }
            i += 1;
            let start = i;
            loop {
                if i >= chars.len() {
                    break;
                }
                if chars[i] == '"' && (1..=hashes).all(|k| at(i + k) == '#') {
                    break;
                }
                i += 1;
            }
            out.literals
                .push((line, chars[start..i.min(chars.len())].iter().collect()));
            i += 1 + hashes;
        } else if c == '"' {
            let line = line_of(i);
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            let written: String = chars[start..i.min(chars.len())].iter().collect();
            out.literals.push((line, unescape(&written)));
            i += 1;
        } else if c == '\'' && (at(i + 2) == '\'' || at(i + 1) == '\\') {
            // A character literal. A lifetime has no closing quote.
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.identifiers.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    out
}

/// The text of an ordinary Rust string literal as the program holds it:
/// with its escapes decoded. SQL is scanned as Postgres gets it, so `\n`
/// in the source is a line break, which ends a `--` comment, and `\"` is
/// a quote. A raw string has no escapes and does not pass through here.
fn unescape(written: &str) -> String {
    let mut out = String::new();
    let mut chars = written.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
            }
            Some('u') => {
                // `\u{...}`: the closing brace is read and dropped.
                let hex: String = chars
                    .by_ref()
                    .skip_while(|&c| c == '{')
                    .take_while(|&c| c != '}')
                    .filter(|&c| c != '_')
                    .collect();
                out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
            }
            // A backslash at the end of a line joins the next line and
            // drops the white space it starts with.
            Some('\n') => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            // `\\`, `\"` and `\'`.
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// The identifiers in Rust source, see [`scan`].
fn identifiers(source: &str) -> Vec<String> {
    scan(source).identifiers
}

/// The comment that allows a count aggregate in SQL: `internal count:`
/// and a reason why its result never leaves the module. It stands in a
/// Rust `//` comment on the line where the SQL literal starts or in the
/// comment lines right above that line, or as an SQL `--` comment inside
/// the literal.
const INTERNAL_COUNT_MARKER: &str = "internal count:";

/// The count aggregates the module may use, as (file name, SQL finding),
/// each marked with [`INTERNAL_COUNT_MARKER`] where it stands. There is none.
const ALLOWED_INTERNAL_COUNTS: &[(&str, &str)] = &[];

/// A token of SQL that [`sql_counts`] reads.
#[derive(Debug, PartialEq, Eq)]
enum SqlToken {
    /// A word: a keyword, a function or an unquoted name, in lowercase.
    Word(String),
    /// A quoted name, `"..."`, as written.
    Quoted(String),
    /// `(`.
    Open,
}

/// The tokens of `sql` that matter for counts. It skips comments, `--` to
/// the end of the line and `/* */`, nested too, and string constants,
/// `'...'`. Every other character that is not part of a word, a quoted
/// name or `(` is skipped.
fn sql_tokens(sql: &str) -> Vec<SqlToken> {
    let chars: Vec<char> = sql.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let word_char = |c: char| c.is_alphanumeric() || c == '_';
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '-' && at(i + 1) == '-' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            let mut depth = 0usize;
            while i < chars.len() {
                if chars[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if c == '\'' || c == '"' {
            // A doubled quote inside is read as the end and the start of
            // two pieces, which is the same for this purpose.
            let start = i + 1;
            i = start;
            while i < chars.len() && chars[i] != c {
                i += 1;
            }
            if c == '"' {
                tokens.push(SqlToken::Quoted(chars[start..i].iter().collect()));
            }
            i += 1;
        } else if c == '(' {
            tokens.push(SqlToken::Open);
            i += 1;
        } else if word_char(c) {
            let start = i;
            while i < chars.len() && word_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            tokens.push(SqlToken::Word(word.to_lowercase()));
        } else {
            i += 1;
        }
    }
    tokens
}

/// The count aggregates and count-like names in one piece of SQL.
///
/// - `count(`: the word `count` in any case, then `(`, with any space or
///   comments between, as in `COUNT /* rows */ (*)`.
/// - `name x`: any other word or quoted name `x` that looks like a count,
///   see [`is_count_name`]. That covers a column or table named like a
///   count, and an alias with `AS` or without, as in
///   `SELECT 1 follower_count`.
///
/// It reads tokens and does not parse SQL. So it does not see a count that
/// has no count-like name, such as `sum(1)` or
/// `array_length(array_agg(x), 1)` under a neutral alias. It skips string
/// constants in single quotes, but not dollar-quoted strings. It reads
/// only SQL in string literals of the source, not SQL assembled from other
/// values at run time.
fn sql_counts(sql: &str) -> Vec<String> {
    let tokens = sql_tokens(sql);
    let mut found = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match token {
            SqlToken::Word(word)
                if word == "count" && tokens.get(i + 1) == Some(&SqlToken::Open) =>
            {
                found.push("count(".to_owned());
            }
            SqlToken::Word(name) | SqlToken::Quoted(name) if is_count_name(name) => {
                found.push(format!("name {name}"));
            }
            _ => {}
        }
    }
    found
}

/// Whether the SQL literal starting on `line` (from 1) of `source`, with
/// text `sql`, carries the marker with a reason.
fn marked_internal(source: &str, line: usize, sql: &str) -> bool {
    let has_reason = |text: &str| {
        text.find(INTERNAL_COUNT_MARKER).is_some_and(|at| {
            let reason = text[at + INTERNAL_COUNT_MARKER.len()..].trim();
            reason.split_whitespace().count() >= 3
        })
    };
    if sql
        .lines()
        .filter_map(|text| text.split_once("--").map(|(_, comment)| comment))
        .any(has_reason)
    {
        return true;
    }
    let lines: Vec<&str> = source.lines().collect();
    let Some(index) = line.checked_sub(1) else {
        return false;
    };
    let same_line = lines
        .get(index)
        .and_then(|text| text.split_once("//"))
        .is_some_and(|(_, comment)| has_reason(comment));
    let above = lines[..index.min(lines.len())]
        .iter()
        .rev()
        .take_while(|text| text.trim_start().starts_with("//"))
        .any(|text| has_reason(text));
    same_line || above
}

/// Every count finding in `source`: (line, finding, marked internal).
fn count_findings(source: &str) -> Vec<(usize, String, bool)> {
    scan(source)
        .literals
        .into_iter()
        .flat_map(|(line, sql)| {
            let marked = marked_internal(source, line, &sql);
            sql_counts(&sql)
                .into_iter()
                .map(move |finding| (line, finding, marked))
        })
        .collect()
}

#[test]
fn the_sql_scan_finds_count_aggregates_and_aliases() {
    let source = r##"
        let a = "SELECT count(*) FROM profiles.handles";
        let b = "SELECT COUNT (handle) FROM profiles.handles";
        let c = "SELECT handle AS follower_total FROM profiles.handles";
        let d = r#"SELECT handle AS "likes" FROM profiles.handles"#;
        let e = "SELECT account FROM profiles.accounts";
        let f = "SELECT discount(handle), encounter FROM x";
        let g = "SELECT handle AS held FROM profiles.handles";
        let h = "SELECT COUNT /* rows */ (*) FROM t";
        let i = "SELECT count -- rows
                 (*) FROM t";
        let j = "SELECT 1 follower_count FROM t";
        let k = "SELECT handle tally, counter_part FROM t";
        let l = r#"SELECT "Follower Count" FROM t"#;
        let m = "SELECT 'likes', 'count(*)' AS label FROM t";
        let n = "SELECT x FROM t -- follower_count, count(*)";
        let o = "SELECT x /* views /* nested */ count(*) */ FROM t";
        let p = "SELECT x FROM t WHERE c = 'it''s' AND d = 'views'";
        let q = "SELECT 1 -- annotation\n, count(*) FROM t";
        let r = "SELECT \"follower_count\" FROM t";
        let s = "SELECT 1 -- a comment \
                 that goes on, count(*) FROM t";
        let t = "SELECT 1 -- annotation\u{a}, count(*) FROM t -- \x0a, likes";
        // counts in comments are not SQL: count(*)
    "##;
    let found: Vec<(usize, String)> = count_findings(source)
        .into_iter()
        .map(|(line, finding, marked)| {
            assert!(!marked, "{finding}");
            (line, finding)
        })
        .collect();
    assert_eq!(
        found,
        [
            (2, "count(".to_owned()),
            (3, "count(".to_owned()),
            (4, "name follower_total".to_owned()),
            (5, "name likes".to_owned()),
            (9, "count(".to_owned()),
            (10, "count(".to_owned()),
            (12, "name follower_count".to_owned()),
            (13, "name tally".to_owned()),
            (13, "name counter_part".to_owned()),
            (14, "name Follower Count".to_owned()),
            (19, "count(".to_owned()),
            (20, "name follower_count".to_owned()),
            (23, "count(".to_owned()),
            (23, "name likes".to_owned()),
        ]
    );
}

#[test]
fn the_sql_scan_reads_source_with_cr_lf_line_ends_as_rust_does() {
    let source = "let q = \"SELECT co\\\r\nunt(*) FROM t\";\r\n\
                  let r = \"SELECT 1 -- note\r\n, count(*) FROM t\";\r\n";
    let found: Vec<(usize, String)> = count_findings(source)
        .into_iter()
        .map(|(line, finding, _)| (line, finding))
        .collect();
    assert_eq!(found, [(1, "count(".to_owned()), (3, "count(".to_owned())]);
}

#[test]
fn a_count_is_allowed_only_with_a_reason_where_it_stands() {
    let marked_above = r#"
        // internal count: compared with the batch size, never returned
        let a = sqlx::query_scalar("SELECT count(*) FROM profiles.handles");
    "#;
    let marked_inline = r#"
        let a = "SELECT count(*) FROM t"; // internal count: decides a retry, never sent
    "#;
    let marked_in_sql = r#"
        let a = "SELECT count(*) -- internal count: only checks emptiness here
                 FROM t";
    "#;
    for source in [marked_above, marked_inline, marked_in_sql] {
        let found = count_findings(source);
        assert_eq!(found.len(), 1, "{source}");
        assert!(found[0].2, "{source}");
    }
    let no_reason = r#"
        // internal count:
        let a = "SELECT count(*) FROM t";
    "#;
    let too_far = r#"
        // internal count: compared with the batch size, never returned
        let b = 1;
        let a = "SELECT count(*) FROM t";
    "#;
    let other_comment = r#"
        // the number of handles
        let a = "SELECT count(*) FROM t";
    "#;
    for source in [no_reason, too_far, other_comment] {
        let found = count_findings(source);
        assert_eq!(found.len(), 1, "{source}");
        assert!(!found[0].2, "{source}");
    }
}

#[test]
fn the_module_sql_has_no_count_except_the_allowed_ones() {
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut sql_seen = false;
    let mut allowed = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap_or_else(|err| panic!("{err}"));
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        sql_seen |= scan(&source)
            .literals
            .iter()
            .any(|(_, text)| text.contains("FROM profiles."));
        for (line, finding, marked) in count_findings(&source) {
            assert!(
                marked,
                "{finding} at {}:{line} looks like a count. If its result never leaves the \
                 module, say why in a comment that starts with `{INTERNAL_COUNT_MARKER}`.",
                file.display()
            );
            allowed.push((name.clone(), finding));
        }
    }
    assert!(sql_seen, "the scan found no SQL");
    let expected: Vec<(String, String)> = ALLOWED_INTERNAL_COUNTS
        .iter()
        .map(|&(file, finding)| (file.to_owned(), finding.to_owned()))
        .collect();
    assert_eq!(allowed, expected);
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display()));
    for entry in entries {
        let path = entry.unwrap_or_else(|err| panic!("{err}")).path();
        if path.is_dir() {
            // The crate's own tests are not the module.
            if path.file_name().is_some_and(|name| name != "tests") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn the_identifier_scan_skips_comments_and_literals() {
    let source = r##"
        // follower_count in a comment
        /* likes in a block */
        let a = "views in a string";
        let b = r#"total in a raw "string""#;
        let c = 'x';
        fn f<'a>(handle: &'a str) {}
        struct FollowerCount;
    "##;
    let names = identifiers(source);
    assert!(names.contains(&"handle".to_owned()), "{names:?}");
    assert!(names.contains(&"FollowerCount".to_owned()), "{names:?}");
    for hidden in ["follower_count", "likes", "views", "total"] {
        assert!(!names.contains(&hidden.to_owned()), "{hidden}");
    }
}

#[test]
fn no_identifier_in_the_source_is_named_like_a_count() {
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.iter().any(|f| f.ends_with("store.rs")), "{files:?}");
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap_or_else(|err| panic!("{err}"));
        for name in identifiers(&source) {
            assert!(!is_count_name(&name), "{name} in {}", file.display());
        }
    }
}
