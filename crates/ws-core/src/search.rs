//! What the searches of the modules share: the text a person looks for, and
//! how it matches a name or other words.

use sqlx::PgConnection;
use unicode_normalization::UnicodeNormalization;

/// The shortest text a search accepts, in characters.
const MIN_TEXT: usize = 2;

/// The longest text a search accepts, in characters.
const MAX_TEXT: usize = 100;

/// The most lexemes a search accepts. One word without spaces, such as a
/// URL, can give many, so the length alone does not bound the tsquery.
const MAX_LEXEMES: i64 = 8;

/// How many words a search that refuses no text looks for.
const MAX_WORDS: i64 = 8;

/// Why a search refuses its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchTextError {
    /// Whether it has fewer than 2 characters, which has a code of its own.
    pub too_short: bool,
    /// The rule it breaks, as a sentence.
    pub detail: &'static str,
}

/// The text of the parameter `q`, NFC-normalised and trimmed: 2 to 100
/// characters, none of them a control character.
pub fn search_text(q: Option<&[u8]>) -> Result<String, SearchTextError> {
    let refused = |too_short, detail| SearchTextError { too_short, detail };
    let bytes = q.ok_or(refused(false, "The q parameter is required."))?;
    let text =
        std::str::from_utf8(bytes).map_err(|_| refused(false, "The query is not valid text."))?;
    if text.chars().any(char::is_control) {
        return Err(refused(false, "The query holds a control character."));
    }
    let text = text.nfc().collect::<String>().trim().to_owned();
    match text.chars().count() {
        ..MIN_TEXT => Err(refused(true, "The query must be at least 2 characters.")),
        MIN_TEXT..=MAX_TEXT => Ok(text),
        _ => Err(refused(false, "The query must be at most 100 characters.")),
    }
}

/// The tsquery that matches a name with every word of `text` as a word
/// prefix, from the lexemes the `simple` parser finds, without those of
/// one character. Empty if none is left. `quote_literal` keeps every
/// character of a lexeme out of the tsquery syntax. Refuses more than 8
/// lexemes with the inner error.
pub async fn name_tsquery(
    conn: &mut PgConnection,
    text: &str,
) -> Result<Result<String, SearchTextError>, sqlx::Error> {
    let (tsquery, lexemes): (Option<String>, i64) = sqlx::query_as(
        "SELECT string_agg(quote_literal(lexeme) || ':*', ' & ')
                    FILTER (WHERE length(lexeme) >= 2),
                count(*)
         FROM unnest(to_tsvector('simple', $1))",
    )
    .bind(text)
    .fetch_one(conn)
    .await?;
    Ok(if lexemes > MAX_LEXEMES {
        Err(SearchTextError {
            too_short: false,
            detail: "The query must have at most 8 terms.",
        })
    } else {
        Ok(tsquery.unwrap_or_default())
    })
}

/// `text` as a search that refuses none reads it: NFC-normalised, and with a
/// space for each control character and each mark of ASCII. Without them the
/// parser of Postgres finds words alone: it would keep `moss.north` as the
/// name of a host, and drop `<fern>` as a tag.
pub fn plain_text(text: &str) -> String {
    text.nfc()
        .map(|c| {
            if c.is_control() || c.is_ascii_punctuation() {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// The tsquery that matches a [`plain_text`] with every word of `text` as the
/// start of a word, one of a single character as a whole word, or with the
/// same stem in one of the `languages`, which name text search configurations.
/// Empty if `text` has no word. Refuses nothing: of a longer text it takes the
/// first 100 characters, and of those the first 8 different words.
pub async fn words_tsquery(
    conn: &mut PgConnection,
    text: &str,
    languages: &[&str],
) -> Result<String, sqlx::Error> {
    let text: String = plain_text(text).chars().take(MAX_TEXT).collect();
    sqlx::query_scalar(
        "SELECT coalesce(string_agg('(' || concat_ws(' | ',
                    quote_literal(lexeme) || CASE WHEN length(lexeme) > 1 THEN ':*' ELSE '' END,
                    (SELECT string_agg(nullif(plainto_tsquery(l::regconfig, lexeme)::text, ''), ' | ')
                     FROM unnest($3::text[]) AS l)) || ')', ' & '), '')
         FROM (SELECT lexeme FROM unnest(to_tsvector('simple', $1))
               ORDER BY positions[1] LIMIT $2) AS words",
    )
    .bind(text)
    .bind(MAX_WORDS)
    .bind(languages)
    .fetch_one(conn)
    .await
}
