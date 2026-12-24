//! The operator's legal texts over HTTP. [`ws_app::legal`] reads them.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path as PathParam, State};
use axum::http::{HeaderValue, StatusCode, header};
use ws_app::legal::{LegalDocument, LegalLanguage, LegalText, LegalTexts};
use ws_core::{AppState, Problem};

/// The texts are the same for everyone and change with a restart. Five
/// minutes keep a page quick to open again, and a corrected text reaches
/// readers soon.
const CACHE: HeaderValue = HeaderValue::from_static("public, max-age=300");

/// Never from a cache unasked: whoever accepts terms that changed gets no
/// account, or cannot give, and has to see the new ones next.
const TERMS_CACHE: HeaderValue = HeaderValue::from_static("no-cache");

/// A legal text of the operator.
///
/// The legal notice, the privacy statement, the terms, the community
/// guidelines, the contact points or the terms for people who give money, in
/// the language asked for, or in the other one where the operator publishes
/// only that. The same for every caller, without a signature. A hub publishes
/// the first five or none, and the last only where it takes payments.
#[utoipa::path(
    get,
    path = "/legal/{document}/{language}",
    tag = "legal",
    params(
        ("document" = LegalDocument, Path, description = "Which text."),
        ("language" = LegalLanguage, Path, description = "The reader's language."),
    ),
    responses(
        (status = 200, description = "The text. `Cache-Control: public, max-age=300`, and `no-cache` for both terms.", body = LegalText),
        (
            status = 404,
            description = "`no_legal_texts`: the operator of this hub publishes none, or no \
                           terms for people who give money. Without a \
                           code: there is no such document or language.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn legal_text(
    State(state): State<AppState>,
    key: Result<PathParam<(LegalDocument, LegalLanguage)>, PathRejection>,
) -> Result<([(header::HeaderName, HeaderValue); 1], Json<LegalText>), Problem> {
    let not_found = || Problem::new(StatusCode::NOT_FOUND);
    let PathParam((document, language)) = key.map_err(|_| not_found())?;
    let text = state
        .extension::<LegalTexts>()
        .and_then(|texts| texts.find(document, language))
        .ok_or_else(|| {
            not_found()
                .with_code("no_legal_texts")
                .with_detail("The operator of this hub publishes no such text.")
        })?;
    let cache = if matches!(document, LegalDocument::Terms | LegalDocument::Support) {
        TERMS_CACHE
    } else {
        CACHE
    };
    Ok(([(header::CACHE_CONTROL, cache)], Json(text.clone())))
}
