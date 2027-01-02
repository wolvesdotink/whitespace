//! Tests of the generated OpenAPI document. None of them need a database.

use crate::common;

use std::path::Path;

const REGENERATE: &str = "cargo run -p ws-api -- --print-openapi > api/openapi.json";

fn committed_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../api/openapi.json")
}

#[test]
fn committed_document_matches_the_code() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let generated = ws_api::openapi_json(&registry).unwrap_or_else(|err| panic!("{err}"));
    let committed = std::fs::read_to_string(committed_path()).unwrap_or_else(|err| {
        panic!("cannot read api/openapi.json ({err}). Generate it from the repository root with: {REGENERATE}")
    });
    assert!(
        committed == generated,
        "api/openapi.json differs from the API description in the code. \
         Regenerate it from the repository root with: {REGENERATE}"
    );
}

#[test]
fn print_openapi_flag_prints_the_document() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--print-openapi")
        .env_remove("DATABASE_URL")
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert!(output.status.success(), "{output:?}");
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let generated = ws_api::openapi_json(&registry).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), generated);
}

#[test]
fn documents_health_endpoints_and_problem_details() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc =
        serde_json::to_value(ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}")))
            .unwrap_or_else(|err| panic!("{err}"));
    assert!(doc["paths"]["/healthz"]["get"].is_object(), "{doc:#}");
    let readyz = &doc["paths"]["/readyz"]["get"]["responses"];
    assert_eq!(
        readyz["503"]["content"]["application/problem+json"]["schema"]["$ref"],
        "#/components/schemas/Problem"
    );
    let problem = &doc["components"]["schemas"]["Problem"];
    assert_eq!(
        problem["required"],
        serde_json::json!(["type", "title", "status"])
    );
}

/// What an unsigned route documents that also returns what accounts keep
/// for people who are signed in.
fn reading_pass() -> serde_json::Value {
    serde_json::json!([{}, {ws_core::READING_PASS_SECURITY_SCHEME: []}])
}

#[test]
fn documents_the_identity_routes_and_the_signature_scheme() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc =
        serde_json::to_value(ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}")))
            .unwrap_or_else(|err| panic!("{err}"));
    let scheme = &doc["components"]["securitySchemes"][ws_core::SIGNATURE_SECURITY_SCHEME];
    assert_eq!(scheme["type"], "apiKey", "{doc:#}");
    assert_eq!(scheme["in"], "header");
    assert_eq!(scheme["name"], "Whitespace-Signature");

    let paths = &doc["paths"];
    for (path, method, signed) in [
        ("/identity/reservations", "post", false),
        ("/identity/accounts", "post", true),
        ("/identity/accounts/{account}/certificates", "post", true),
        ("/identity/accounts/{account}/revocations", "post", true),
        ("/identity/accounts/{account}/sign-outs", "post", false),
        ("/identity/accounts/{account}/keys", "get", true),
    ] {
        let operation = &paths[path][method];
        assert!(operation.is_object(), "{path} is not documented");
        let security = &operation["security"];
        if signed {
            assert_eq!(
                security,
                &serde_json::json!([{ws_core::SIGNATURE_SECURITY_SCHEME: []}]),
                "{path}"
            );
        } else {
            assert!(security.is_null(), "{path} must not require a signature");
        }
    }
    let problem = &doc["components"]["schemas"]["Problem"]["properties"]["code"];
    assert_eq!(
        problem["type"],
        serde_json::json!(["string", "null"]),
        "{problem}"
    );
}

#[test]
fn documents_the_profiles_routes() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc =
        serde_json::to_value(ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}")))
            .unwrap_or_else(|err| panic!("{err}"));
    let paths = &doc["paths"];
    for (path, method, signed, statuses) in [
        (
            "/profiles/me",
            "put",
            true,
            &[
                "200", "201", "400", "401", "409", "410", "413", "422", "429",
            ][..],
        ),
        (
            "/profiles/me",
            "get",
            true,
            &["200", "400", "401", "404", "429"][..],
        ),
        (
            "/profiles/me",
            "delete",
            true,
            &["204", "400", "401", "404", "410", "429"][..],
        ),
        (
            "/profiles/{handle}",
            "get",
            false,
            &["200", "401", "404", "429"][..],
        ),
        (
            "/profiles/by-account",
            "get",
            false,
            &["200", "400", "401", "429"][..],
        ),
        (
            "/profiles/by-account/{account}",
            "get",
            false,
            &["200", "400", "401", "404", "429"][..],
        ),
    ] {
        let operation = &paths[path][method];
        assert!(operation.is_object(), "{method} {path} is not documented");
        let security = &operation["security"];
        if signed {
            assert_eq!(
                security,
                &serde_json::json!([{ws_core::SIGNATURE_SECURITY_SCHEME: []}]),
                "{path}"
            );
        } else {
            assert_eq!(security, &reading_pass(), "{path}");
        }
        let mut documented: Vec<&str> = operation["responses"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(status, _)| status.as_str())
            .collect();
        documented.sort_unstable();
        assert_eq!(documented, statuses, "{method} {path}");
    }
    let pointer = &doc["components"]["schemas"]["Problem"]["properties"]["pointer"];
    assert_eq!(
        pointer["type"],
        serde_json::json!(["string", "null"]),
        "{pointer}"
    );
}

#[test]
fn documents_the_social_routes() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc =
        serde_json::to_value(ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}")))
            .unwrap_or_else(|err| panic!("{err}"));
    let paths = &doc["paths"];
    let expected = [
        (
            "/social/following/{account}",
            "put",
            &[
                "200", "201", "400", "401", "404", "409", "410", "413", "422", "429",
            ][..],
        ),
        (
            "/social/following/{account}",
            "delete",
            &["204", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/following/{account}",
            "get",
            &["200", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/following",
            "get",
            &["200", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/followers",
            "get",
            &["200", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/followers/{account}",
            "delete",
            &["204", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/me",
            "get",
            &["200", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/pages/{page}",
            "get",
            &["200", "400", "401", "404", "410", "413", "429"][..],
        ),
        (
            "/social/blocks/{account}",
            "put",
            &[
                "200", "201", "400", "401", "404", "409", "410", "413", "422", "429",
            ][..],
        ),
        (
            "/social/blocks/{account}",
            "delete",
            &["204", "400", "401", "404", "410", "413", "429"][..],
        ),
        (
            "/social/blocks/{account}",
            "get",
            &["200", "400", "401", "404", "410", "413", "429"][..],
        ),
        (
            "/social/blocks",
            "get",
            &["200", "400", "401", "404", "410", "413", "429"][..],
        ),
        (
            "/social/post-likes/{post_id}",
            "put",
            &["200", "400", "401", "404", "409", "410", "413", "429"][..],
        ),
        (
            "/social/post-likes/{post_id}",
            "delete",
            &["204", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/post-likes",
            "get",
            &["200", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/post-likes/{post_id}/likers",
            "get",
            &["200", "400", "401", "404", "410", "413", "429"][..],
        ),
        (
            "/social/story-likes/{story_id}",
            "put",
            &["200", "400", "401", "404", "409", "410", "413", "429"][..],
        ),
        (
            "/social/story-likes/{story_id}",
            "delete",
            &["204", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/story-likes",
            "get",
            &["200", "400", "401", "410", "413", "429"][..],
        ),
        (
            "/social/story-likes/{story_id}/likers",
            "get",
            &["200", "400", "401", "404", "410", "413", "429"][..],
        ),
    ];
    // Every route of the module is signed and listed here.
    let social: usize = paths
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(path, _)| path.starts_with("/social/"))
        .map(|(_, item)| item.as_object().map_or(0, serde_json::Map::len))
        .sum();
    assert_eq!(social, expected.len());
    for (path, method, statuses) in expected {
        let operation = &paths[path][method];
        assert!(operation.is_object(), "{method} {path} is not documented");
        assert_eq!(
            operation["security"],
            serde_json::json!([{ws_core::SIGNATURE_SECURITY_SCHEME: []}]),
            "{method} {path}"
        );
        assert_eq!(
            operation["tags"],
            serde_json::json!(["social"]),
            "{method} {path}"
        );
        let mut documented: Vec<&str> = operation["responses"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(status, _)| status.as_str())
            .collect();
        documented.sort_unstable();
        assert_eq!(documented, statuses, "{method} {path}");
    }
    // The likers list states its order and pages like the follow lists.
    let likers = &paths["/social/post-likes/{post_id}/likers"]["get"];
    assert!(
        likers["description"]
            .as_str()
            .unwrap_or_default()
            .contains("newest"),
        "{likers:#}"
    );
    let names: Vec<&str> = likers["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|parameter| parameter["name"].as_str())
        .collect();
    assert_eq!(names, ["post_id", "cursor", "limit", "organisation"]);
    // Both lists state their order.
    for path in ["/social/following", "/social/followers"] {
        let description = paths[path]["get"]["description"]
            .as_str()
            .unwrap_or_default();
        assert!(
            description.contains("newest follow first"),
            "{path}: {description}"
        );
        let names: Vec<&str> = paths[path]["get"]["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|parameter| parameter["name"].as_str())
            .collect();
        assert_eq!(names, ["cursor", "limit"], "{path}");
    }
}

#[test]
fn module_paths_appear_under_the_module_name() {
    let doc = serde_json::to_value(
        ws_api::openapi(&common::registry()).unwrap_or_else(|err| panic!("{err}")),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let paths = doc["paths"]
        .as_object()
        .unwrap_or_else(|| panic!("no paths: {doc:#}"));
    let mut names: Vec<&str> = paths.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "/healthz",
            "/legal/{document}/{language}",
            "/probe/echo",
            "/probe/item",
            "/probe/items",
            "/probe/signed",
            "/probe/slow",
            "/readyz"
        ]
    );
    assert!(paths["/probe/items"]["post"]["requestBody"].is_object());
    assert_eq!(
        doc["components"]["schemas"]["Item"]["properties"]["name"]["type"],
        "string"
    );
}

#[test]
fn documents_the_posts_routes() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc =
        serde_json::to_value(ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}")))
            .unwrap_or_else(|err| panic!("{err}"));
    let paths = &doc["paths"];
    let expected = [
        (
            "/posts/{post_id}",
            "put",
            true,
            &[
                "200", "201", "400", "401", "403", "404", "409", "410", "413", "422", "429", "503",
            ][..],
        ),
        (
            "/posts/{post_id}",
            "get",
            false,
            &["200", "400", "401", "404", "429", "500", "503"][..],
        ),
        (
            "/posts/{post_id}",
            "delete",
            true,
            &["204", "400", "401", "403", "404", "410", "413", "429"][..],
        ),
        (
            "/posts/{post_id}/pages",
            "put",
            true,
            &["204", "400", "401", "404", "409", "410", "413", "429"][..],
        ),
        (
            "/posts/{post_id}/pages/{page}",
            "delete",
            true,
            &["204", "400", "401", "404", "410", "413", "429"][..],
        ),
        (
            "/posts/{post_id}/topic",
            "put",
            true,
            &["204", "400", "401", "404", "409", "410", "413", "429"][..],
        ),
        (
            "/posts/{post_id}/area",
            "put",
            true,
            &[
                "204", "400", "401", "403", "404", "409", "410", "413", "429",
            ][..],
        ),
        ("/posts/areas", "get", false, &["200", "400", "429"][..]),
        (
            "/posts/by-area/{area}",
            "get",
            false,
            &["200", "400", "401", "429", "500", "503"][..],
        ),
        (
            "/posts/by-topic/{topic}",
            "get",
            false,
            &["200", "400", "401", "429", "500", "503"][..],
        ),
        (
            "/posts/own",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429", "500", "503"][..],
        ),
        (
            "/posts/{post_id}/publisher",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429"][..],
        ),
        (
            "/posts/by-account/{account}",
            "get",
            false,
            &["200", "400", "401", "429", "500", "503"][..],
        ),
        (
            "/posts/highlights/{account}",
            "get",
            false,
            &["200", "400", "401", "429", "500", "503"][..],
        ),
        (
            "/posts/by-project/{project}",
            "get",
            true,
            &["200", "400", "401", "413", "429", "500", "503"][..],
        ),
        (
            "/posts/{post_id}/in-project",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429", "500", "503"][..],
        ),
        (
            "/posts/explore",
            "get",
            false,
            &["200", "400", "401", "429", "500", "503"][..],
        ),
        (
            "/posts/search",
            "get",
            false,
            &["200", "400", "401", "429", "500", "503"][..],
        ),
        (
            "/posts/feed",
            "get",
            true,
            &["200", "400", "401", "410", "413", "429", "500", "503"][..],
        ),
        (
            "/posts/withheld/{post_id}",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429", "500", "503"][..],
        ),
        (
            "/posts/views",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429"][..],
        ),
        (
            "/posts/views",
            "post",
            true,
            &["204", "400", "401", "413", "429"][..],
        ),
        (
            "/posts/collections",
            "get",
            false,
            &["200", "400", "401", "429"][..],
        ),
        (
            "/posts/collections/{id}",
            "get",
            false,
            &["200", "400", "401", "404", "429", "500", "503"][..],
        ),
        (
            "/posts/collections/mine",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429"][..],
        ),
        (
            "/posts/collections/mine",
            "put",
            true,
            &["204", "400", "401", "403", "404", "410", "413", "429"][..],
        ),
        (
            "/posts/{post_id}/collections",
            "get",
            true,
            &["200", "400", "401", "404", "413", "429"][..],
        ),
        (
            "/posts/{post_id}/collections",
            "put",
            true,
            &["204", "400", "401", "403", "404", "410", "413", "429"][..],
        ),
        (
            "/posts/staff/collections",
            "get",
            true,
            &["200", "401", "403", "429"][..],
        ),
        (
            "/posts/staff/collections/{id}",
            "put",
            true,
            &[
                "200", "400", "401", "403", "404", "409", "413", "422", "429",
            ][..],
        ),
        (
            "/posts/staff/collections/{id}",
            "delete",
            true,
            &["204", "400", "401", "403", "404", "429"][..],
        ),
        (
            "/posts/staff/candidates/{post_id}",
            "get",
            true,
            &["200", "400", "401", "403", "404", "429", "500", "503"][..],
        ),
    ];
    let posts: usize = paths
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(path, _)| path.starts_with("/posts/"))
        .map(|(_, item)| item.as_object().map_or(0, serde_json::Map::len))
        .sum();
    assert_eq!(posts, expected.len());
    for (path, method, signed, statuses) in expected {
        let operation = &paths[path][method];
        assert!(operation.is_object(), "{method} {path} is not documented");
        let security = if signed {
            serde_json::json!([{ws_core::SIGNATURE_SECURITY_SCHEME: []}])
        } else if path == "/posts/areas" {
            // Names of places alone: nothing that an account published.
            serde_json::Value::Null
        } else {
            reading_pass()
        };
        assert_eq!(operation["security"], security, "{method} {path}");
        assert_eq!(
            operation["tags"],
            serde_json::json!(["posts"]),
            "{method} {path}"
        );
        let mut documented: Vec<&str> = operation["responses"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(status, _)| status.as_str())
            .collect();
        documented.sort_unstable();
        assert_eq!(documented, statuses, "{method} {path}");
        // Every 503 that can carry `busy` declares `Retry-After`.
        let unavailable = &operation["responses"]["503"];
        let busy = unavailable["description"]
            .as_str()
            .is_some_and(|d| d.contains("`busy`"));
        assert_eq!(
            unavailable["headers"]["Retry-After"].is_object(),
            busy,
            "{method} {path}"
        );
    }
    // The tag says how the lists are sorted.
    let tag = doc["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|tag| tag["name"] == "posts")
        .unwrap_or_else(|| panic!("no posts tag"));
    let description = tag["description"].as_str().unwrap_or_default();
    assert!(description.contains("How this is sorted"), "{description}");
    assert!(description.contains("newest_first"), "{description}");
}
