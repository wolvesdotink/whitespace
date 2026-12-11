//! The architecture test of docs/PLAN.md, "Likes, counts and comments":
//! counts are visible only to the account they belong to, so a profile has
//! none. No table, column, type, field, event member, route or schema of
//! this module may be named like a count.
//!
//! The names come from four places: the database after migrating, the
//! OpenAPI description of the routes, the JSON of each event, and every
//! identifier in the crate's source outside its tests.

mod common;

use std::path::{Path, PathBuf};

use common::{COUNT_WORDS, assert_no_count_keys, is_count_name, json_keys, words};
use serde_json::Value;
use sqlx::PgPool;
use ws_core::Module;
use ws_profiles::Profiles;
use ws_profiles::events::{ProfileCreated, ProfileDeleted, ProfileField, ProfileUpdated};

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
    let events = [
        serde_json::to_value(ProfileCreated {
            account: id.clone(),
            handle: "quill.fern".to_owned(),
            at: 1,
        }),
        serde_json::to_value(ProfileUpdated {
            account: id.clone(),
            changed: vec![
                ProfileField::Handle,
                ProfileField::DisplayName,
                ProfileField::Bio,
            ],
            old_handle: Some("old.fern".to_owned()),
            new_handle: Some("new.fern".to_owned()),
            at: 1,
        }),
        serde_json::to_value(ProfileDeleted {
            account: id,
            handle: "quill.fern".to_owned(),
            at: 1,
        }),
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

/// The identifiers in Rust source: every word token outside comments,
/// string literals and character literals.
fn identifiers(source: &str) -> Vec<String> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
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
            let mut hashes = 0;
            i += 1;
            while at(i) == '#' {
                hashes += 1;
                i += 1;
            }
            i += 1;
            loop {
                if i >= chars.len() {
                    break;
                }
                if chars[i] == '"' && (1..=hashes).all(|k| at(i + k) == '#') {
                    i += 1 + hashes;
                    break;
                }
                i += 1;
            }
        } else if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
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
            out.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    out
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
