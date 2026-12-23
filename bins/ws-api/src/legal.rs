//! The operator's legal texts: read and checked once at start, then served
//! to everyone from memory. `docs/legal-texts.md` gives the operator the
//! names of the files and their format.
//!
//! A hub publishes every document or none: it does not start while one has
//! no file in any language, so no page has to say that only its text is
//! missing. Only the terms for supporters can be missing, and then the hub
//! takes no support.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path as PathParam, State};
use axum::http::{HeaderValue, StatusCode, header};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_app::config::{ConfigError, Vars};
use ws_core::{AppState, Problem};
use ws_identity::CurrentTerms;
use ws_payments::SupportTerms;

/// The setting that names the folder.
pub const LEGAL_TEXTS_DIR: &str = "WS_API_LEGAL_TEXTS_DIR";

/// The setting's value on a hub that publishes no texts on purpose.
const NO_TEXTS: &str = "none";

/// The texts are the same for everyone and change with a restart. Five
/// minutes keep a page quick to open again, and a corrected text reaches
/// readers soon.
const CACHE: HeaderValue = HeaderValue::from_static("public, max-age=300");

/// Never from a cache unasked: whoever accepts terms that changed gets no
/// account, or cannot give, and has to see the new ones next.
const TERMS_CACHE: HeaderValue = HeaderValue::from_static("no-cache");

const APPLIES_FROM: &str = "Applies from: ";

/// A document every operator owes its readers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LegalDocument {
    LegalNotice,
    Privacy,
    Terms,
    Guidelines,
    /// The contact points for users and for authorities.
    Contact,
    /// What a person agrees to who gives money. Only a hub that takes
    /// payments needs it, so it alone can be missing beside the others.
    Support,
}

impl LegalDocument {
    const ALL: [(Self, &'static str); 6] = [
        (Self::LegalNotice, "legal-notice"),
        (Self::Privacy, "privacy"),
        (Self::Terms, "terms"),
        (Self::Guidelines, "guidelines"),
        (Self::Contact, "contact"),
        (Self::Support, "support"),
    ];
}

/// A language the app ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LegalLanguage {
    En,
    De,
}

impl LegalLanguage {
    const ALL: [(Self, &'static str); 2] = [(Self::En, "en"), (Self::De, "de")];
}

/// One document in one language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub(crate) struct LegalText {
    /// The language of this text: the other one than asked for, where the
    /// operator publishes the document in that one only.
    pub language: LegalLanguage,
    /// The day from which the text applies, `YYYY-MM-DD`, as the operator
    /// wrote it.
    #[schema(example = "2027-01-01")]
    pub applies_from: String,
    /// The text, in order. Never empty.
    pub blocks: Vec<LegalBlock>,
}

/// A part of a text. All of it is plain text and none of it markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum LegalBlock {
    Heading { text: String },
    Subheading { text: String },
    Paragraph { runs: Vec<LegalRun> },
    List { items: Vec<Vec<LegalRun>> },
}

/// A stretch of text, which keeps its line breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub(crate) struct LegalRun {
    pub text: String,
    /// Where the text links to, an `https://`, `mailto:` or `tel:` address,
    /// or null for text that is no link.
    pub href: Option<String>,
}

/// The operator's texts, every document in at least one language, which the
/// route finds as an extension of the [`AppState`].
#[derive(Debug, Clone)]
pub struct LegalTexts {
    texts: BTreeMap<(LegalDocument, LegalLanguage), LegalText>,
    terms: CurrentTerms,
    support: Option<SupportTerms>,
}

impl LegalTexts {
    /// Reads the folder that `WS_API_LEGAL_TEXTS_DIR` names, or gives `None`
    /// when it is `none` or not set.
    ///
    /// # Errors
    ///
    /// The first file that is missing, unreadable or not in the format of
    /// this module, or that has the name of no document.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Option<Self>, ConfigError> {
        vars.get(LEGAL_TEXTS_DIR)
            .filter(|dir| dir != NO_TEXTS)
            .map(|dir| Self::read(Path::new(&dir)))
            .transpose()
            .map_err(|reason| ConfigError {
                var: LEGAL_TEXTS_DIR,
                reason,
            })
    }

    fn read(dir: &Path) -> Result<Self, String> {
        let mut names = BTreeSet::new();
        for entry in std::fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))? {
            let name = entry.map_err(|err| err.to_string())?.file_name();
            names.insert(name.to_string_lossy().into_owned());
        }
        let mut texts = BTreeMap::new();
        for (document, stem) in LegalDocument::ALL {
            for (language, suffix) in LegalLanguage::ALL {
                let name = format!("{stem}.{suffix}.md");
                if names.remove(&name) {
                    let text = std::fs::read_to_string(dir.join(&name))
                        .map_err(|err| err.to_string())
                        .and_then(|source| parse(language, &source))
                        .map_err(|reason| format!("{name}: {reason}"))?;
                    texts.insert((document, language), text);
                }
            }
            let is_owed = document != LegalDocument::Support;
            if is_owed && !texts.keys().any(|(found, _)| *found == document) {
                return Err(format!(
                    "{stem} is missing: write {stem}.en.md, {stem}.de.md or both"
                ));
            }
        }
        // A misspelt name would leave its text out without a word.
        match names.iter().find(|name| name.ends_with(".md")) {
            Some(name) => Err(format!("{name} is not the name of a legal text")),
            None => Ok(()),
        }?;
        // The bodies `legal_text` answers with, byte for byte.
        let bodies = |of: LegalDocument| {
            let texts = texts.iter().filter(|((document, _), _)| *document == of);
            let bodies = texts.map(|(_, text)| serde_json::to_string(text));
            bodies
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| err.to_string())
        };
        let (terms, support) = (
            bodies(LegalDocument::Terms)?,
            bodies(LegalDocument::Support)?,
        );
        Ok(Self {
            texts,
            terms: CurrentTerms::new(terms),
            support: (!support.is_empty()).then(|| SupportTerms::new(support)),
        })
    }

    /// `state` with these texts to serve, with their terms as the ones a new
    /// account accepts, and those for supporters, if there are any, as the
    /// ones a payment needs.
    pub fn publish(self, mut state: AppState) -> AppState {
        if let Some(support) = self.support.clone() {
            state = state.with_extension(support);
        }
        state
            .with_extension(self.terms.clone())
            .with_extension(self)
    }

    /// The document in `language`, or in the other one if only that exists.
    fn find(&self, document: LegalDocument, language: LegalLanguage) -> Option<&LegalText> {
        self.texts.get(&(document, language)).or_else(|| {
            LegalLanguage::ALL
                .iter()
                .find_map(|(other, _)| self.texts.get(&(document, *other)))
        })
    }
}

fn parse(language: LegalLanguage, source: &str) -> Result<LegalText, String> {
    let mut lines = source.lines().map(str::trim);
    let applies_from = lines
        .next()
        .and_then(|line| line.strip_prefix(APPLIES_FROM))
        .and_then(ws_core::parse_day)
        .map(ws_core::format_day)
        .ok_or_else(|| format!("the first line must be \"{APPLIES_FROM}YYYY-MM-DD\""))?;

    // Each block with the mark its first line starts with, "" for none.
    let mut marked: Vec<(&str, String)> = Vec::new();
    // Whether the next line without a mark belongs to the last block.
    let mut open = false;
    for line in lines {
        let (mark, text) = match line.split_once(' ') {
            Some((mark @ ("#" | "##" | "-"), text)) => (mark, text.trim()),
            _ => ("", line),
        };
        match marked.last_mut() {
            _ if line.is_empty() => {}
            Some((_, block)) if open && mark.is_empty() => {
                block.push('\n');
                block.push_str(text);
            }
            _ => marked.push((mark, text.to_owned())),
        }
        open = !line.is_empty() && !mark.starts_with('#');
    }
    if marked.iter().all(|(mark, _)| mark.starts_with('#')) {
        return Err("it holds no text".to_owned());
    }

    let mut blocks = Vec::new();
    for (mark, text) in marked {
        match (mark, blocks.last_mut()) {
            ("#", _) => blocks.push(LegalBlock::Heading { text }),
            ("##", _) => blocks.push(LegalBlock::Subheading { text }),
            ("-", Some(LegalBlock::List { items })) => items.push(runs(&text)?),
            ("-", _) => blocks.push(LegalBlock::List {
                items: vec![runs(&text)?],
            }),
            _ => blocks.push(LegalBlock::Paragraph { runs: runs(&text)? }),
        }
    }
    Ok(LegalText {
        language,
        applies_from,
        blocks,
    })
}

/// Splits a text at its links.
fn runs(text: &str) -> Result<Vec<LegalRun>, String> {
    let plain = |text: &str| LegalRun {
        text: text.to_owned(),
        href: None,
    };
    let mut runs = Vec::new();
    let mut rest = text;
    // Where in `rest` to look for the next link.
    let mut from = 0;
    while let Some(middle) = rest[from..].find("](").map(|at| from + at) {
        let target = middle + 2;
        let (Some(open), Some(length)) = (rest[..middle].rfind('['), rest[target..].find(')'))
        else {
            from = target;
            continue;
        };
        let words = &rest[open + 1..middle];
        let href = &rest[target..target + length];
        if words.trim().is_empty() || !is_address(href) {
            return Err(format!(
                "the link [{words}]({href}) needs words and an https://, mailto: or tel: address \
                 in ASCII, without spaces, backslashes or a user name"
            ));
        }
        if open > 0 {
            runs.push(plain(&rest[..open]));
        }
        runs.push(LegalRun {
            text: words.to_owned(),
            href: Some(href.to_owned()),
        });
        rest = &rest[target + length + 1..];
        from = 0;
    }
    if !rest.is_empty() {
        runs.push(plain(rest));
    }
    Ok(runs)
}

/// Whether a link may go to `href`. The app checks the same again before it
/// draws one.
fn is_address(href: &str) -> bool {
    let some = ["mailto:", "tel:"]
        .iter()
        .any(|scheme| href.strip_prefix(scheme).is_some_and(|to| !to.is_empty()));
    let web = href.strip_prefix("https://").is_some_and(names_a_host);
    (some || web) && href.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}

/// Whether an address continues with a host and nothing before it: in
/// `https://bank.example@evil.example` the reader takes a name for the host.
fn names_a_host(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = authority.split_once(':').unwrap_or((authority, "443"));
    host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_becomes_the_closed_set_of_blocks_and_all_else_stays_text() {
        let source = "Applies from: 2027-01-01\r\n\r\n# Reach us\n## By post\nExample street 1\n\
                      12345 Exampletown\n\n- [Write](mailto:help@example.org) or\n  call\n\n\
                      - <b>[1]</b> [x](https://example.org:443/@a) ](\n";
        let text = parse(LegalLanguage::En, source).unwrap_or_else(|err| panic!("{err}"));
        let blocks = json!([
            {"kind": "heading", "text": "Reach us"},
            {"kind": "subheading", "text": "By post"},
            {"kind": "paragraph", "runs": [
                {"text": "Example street 1\n12345 Exampletown", "href": null},
            ]},
            {"kind": "list", "items": [
                [
                    {"text": "Write", "href": "mailto:help@example.org"},
                    {"text": " or\ncall", "href": null},
                ],
                [
                    {"text": "<b>[1]</b> ", "href": null},
                    {"text": "x", "href": "https://example.org:443/@a"},
                    {"text": " ](", "href": null},
                ],
            ]},
        ]);
        assert_eq!(serde_json::to_value(text.blocks).ok(), Some(blocks));
    }

    #[test]
    fn a_file_out_of_form_is_refused_with_the_reason() {
        for (source, reason) in [
            ("# Terms\nText", "the first line"),
            ("Applies from: 2027-02-30\nText", "the first line"),
            ("Applies from: 2027-01-01\n\n# Terms\n", "holds no text"),
            (
                "Applies from: 2027-01-01\n[x](javascript:alert)",
                "javascript:alert",
            ),
            ("Applies from: 2027-01-01\n[x](http://a.example)", "http:"),
            (
                "Applies from: 2027-01-01\n[x](https://a.example/a b)",
                "/a b",
            ),
            (
                "Applies from: 2027-01-01\n[x](https://bank.example@evil.example)",
                "@evil.example",
            ),
            (
                "Applies from: 2027-01-01\n[x](https://bank.example\\@evil.example)",
                "@evil.example",
            ),
            (
                "Applies from: 2027-01-01\n- [ ](https://a.example)",
                "needs words",
            ),
        ] {
            let refused = parse(LegalLanguage::En, source).err().unwrap_or_default();
            assert!(refused.contains(reason), "{source}: {refused:?}");
        }
    }

    #[test]
    fn a_folder_without_a_document_or_with_a_misspelt_name_is_refused() {
        let id: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|e| panic!("{e}"));
        let dir = std::env::temp_dir().join(format!("ws-api-legal-{:x}", u128::from_be_bytes(id)));
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{e}"));
        let refusal_with = |name: &str| {
            std::fs::write(dir.join(name), "Applies from: 2027-01-01\nText")
                .unwrap_or_else(|e| panic!("{e}"));
            LegalTexts::read(&dir).err().unwrap_or_default()
        };
        for name in ["legal-notice.en.md", "privacy.en.md", "terms.en.md"] {
            refusal_with(name);
        }
        let missing = refusal_with("guidelines.en.md");
        let complete = refusal_with("contact.de.md");
        let misspelt = refusal_with("privcay.de.md");
        std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        assert!(missing.starts_with("contact is missing"), "{missing}");
        assert_eq!(complete, "");
        assert_eq!(misspelt, "privcay.de.md is not the name of a legal text");
    }
}
