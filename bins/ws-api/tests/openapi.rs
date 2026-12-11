//! Tests of the generated OpenAPI document. None of them need a database.

mod common;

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
        ("/identity/accounts/{account}/revocations", "post", false),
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
            &["200", "201", "400", "401", "409", "413", "422"][..],
        ),
        (
            "/profiles/me",
            "get",
            true,
            &["200", "400", "401", "404"][..],
        ),
        (
            "/profiles/me",
            "delete",
            true,
            &["204", "400", "401", "404"][..],
        ),
        ("/profiles/{handle}", "get", false, &["200", "404"][..]),
        (
            "/profiles/by-account/{account}",
            "get",
            false,
            &["200", "400", "404"][..],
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
            assert!(security.is_null(), "{path} must not require a signature");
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
