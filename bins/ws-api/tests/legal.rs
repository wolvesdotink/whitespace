//! The operator's legal texts over HTTP.

use crate::common;

use axum::http::StatusCode;
use common::{LEGAL_TEXTS, get, send};
use ws_api::config::Limits;
use ws_app::config::Vars;
use ws_app::legal::{LEGAL_TEXTS_DIR, LegalTexts};
use ws_core::AppState;

fn state() -> AppState {
    let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused")
        .unwrap_or_else(|err| panic!("{err}"));
    AppState::new(pool)
}

fn app(state: AppState) -> axum::Router {
    ws_api::app(&common::registry(), state, Limits::default()).unwrap_or_else(|err| panic!("{err}"))
}

#[tokio::test]
async fn anyone_reads_a_text_in_their_language_or_in_the_only_one_there_is() {
    let vars = Vars::new(|name| (name == LEGAL_TEXTS_DIR).then(|| LEGAL_TEXTS.to_owned()));
    let texts = LegalTexts::from_vars(&vars)
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("the setting was not read"));
    let app = app(state().with_extension(texts));
    for (asked, language) in [
        ("terms/en", "en"),
        ("terms/de", "de"),
        ("privacy/de", "en"),
        ("legal-notice/en", "de"),
        ("support/en", "en"),
    ] {
        let reply = send(&app, get(&format!("/legal/{asked}"))).await;
        assert_eq!(reply.status, StatusCode::OK, "{asked}");
        // A person who agrees to a text agrees to the one of now.
        let cache = if asked.starts_with("terms") || asked.starts_with("support") {
            "no-cache"
        } else {
            "public, max-age=300"
        };
        assert_eq!(reply.header("cache-control"), cache, "{asked}");
        let text = reply.json();
        assert_eq!(text["language"], language, "{asked}");
        assert_eq!(text["applies_from"], "2027-01-01", "{asked}");
    }
    for unknown in ["/legal/terms/fr", "/legal/cookies/en"] {
        let problem = send(&app, get(unknown))
            .await
            .assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem.get("code"), None, "{unknown}");
    }
}

#[tokio::test]
async fn a_hub_without_texts_says_so() {
    let reply = send(&app(state()), get("/legal/terms/en")).await;
    let problem = reply.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "no_legal_texts");
}
