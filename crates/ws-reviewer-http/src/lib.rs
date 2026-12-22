//! [`HttpReviewer`]: a [`CommentReviewer`] that asks a language model
//! served over the chat completions API (`POST {base}/v1/chat/completions`),
//! which vLLM, llama.cpp's server, Ollama and other open-weights model
//! servers share.
//!
//! # What leaves the worker
//!
//! One request per review. The system message holds the task
//! (`src/prompt.md`) and the published guideline
//! (`docs/comment-guideline.md`), both compiled in. The user message is a
//! JSON object with the comment's text and language tag, as
//! [`ReviewInput`] has them, and nothing else. The bearer token, if set,
//! goes in the `Authorization` header only.
//!
//! # What counts as a verdict
//!
//! The answer is data from outside. Only a `200` whose body of at most
//! [`MAX_ANSWER_LEN`] bytes is one chat completion with one choice that
//! finished with `stop`, and whose content is exactly
//! `{"verdict": "pass", "reason": null}`, or `"rephrase"` or `"hold"` with
//! one of the codes of [`ReviewReason`], gives a verdict. Everything else
//! is a [`ReviewError`] with a fixed text, so nothing the model wrote
//! reaches a verdict, a log line or the writer.
//!
//! # Time
//!
//! The crate sets no timeout of its own: the comments module bounds each
//! review, connection included, and drops the future, which closes the
//! connection.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

use std::fmt;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::header::{self, HeaderValue};
use hyper::{Request, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use ws_core::{
    CommentReviewer, MAX_REVIEWS_AT_ONCE, ReviewError, ReviewFuture, ReviewInput, ReviewReason,
    Verdict,
};

/// The largest answer body the reviewer reads. A completion with a valid
/// answer takes well under a kilobyte: the content is at most 52 bytes
/// (`{"verdict":"rephrase","reason":"demeaning_language"}`), and the
/// servers add an id, the model's name, a time and token counts.
pub const MAX_ANSWER_LEN: usize = 16 * 1024;

/// The most tokens the model may write. The longest valid answer is 52
/// bytes, under 30 tokens with any tokenizer; the rest leaves room for
/// spaces. An answer cut off at the limit is refused.
const MAX_TOKENS: u32 = 64;

/// The system message: the task, then the guideline.
const SYSTEM: &str = concat!(
    include_str!("prompt.md"),
    include_str!("../../../docs/comment-guideline.md")
);

/// A setting the reviewer cannot use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidSetting {
    /// The base URL is not usable.
    #[error(
        "is not an http URL with a host and no user, query or fragment; \
         the reviewer speaks plain HTTP, so put a proxy in front for TLS"
    )]
    Base,
    /// The token holds a byte a header cannot carry.
    #[error("holds a character an HTTP header cannot carry")]
    Token,
}

/// Asks a model server about each comment, one connection per review.
#[derive(Clone)]
pub struct HttpReviewer {
    authority: String,
    path: String,
    model: String,
    token: Option<HeaderValue>,
    at_once: u8,
}

impl HttpReviewer {
    /// A reviewer for the server at `base`, such as
    /// `http://127.0.0.1:8000`, that asks the model `model` and sends
    /// `token`, if any, as a bearer token.
    ///
    /// # Errors
    ///
    /// [`InvalidSetting`] if `base` is not an `http` URL with a host, a
    /// port that can be read if it names one, and no user information,
    /// query or fragment, or if `token` cannot go in a header. No error
    /// holds the token.
    pub fn new(base: &str, model: &str, token: Option<&str>) -> Result<Self, InvalidSetting> {
        let uri: Uri = base.parse().map_err(|_| InvalidSetting::Base)?;
        let authority = uri.authority().ok_or(InvalidSetting::Base)?;
        // `Uri` drops a fragment without a word, and gives no port for one
        // it cannot read, which would send the comments to port 80.
        let unread_port = authority.port().is_none() && authority.as_str() != authority.host();
        if uri.scheme_str() != Some("http")
            || uri.query().is_some()
            || base.contains('#')
            || authority.as_str().contains('@')
            || unread_port
        {
            return Err(InvalidSetting::Base);
        }
        let authority = match authority.port() {
            Some(_) => authority.as_str().to_owned(),
            None => format!("{}:80", authority.host()),
        };
        let token = token
            .map(|token| {
                let mut value = HeaderValue::try_from(format!("Bearer {token}"))
                    .map_err(|_| InvalidSetting::Token)?;
                value.set_sensitive(true);
                Ok(value)
            })
            .transpose()?;
        Ok(Self {
            path: format!("{}/v1/chat/completions", uri.path().trim_end_matches('/')),
            authority,
            model: model.to_owned(),
            token,
            at_once: MAX_REVIEWS_AT_ONCE,
        })
    }

    /// The same reviewer, asked for at most `at_once` reviews at once.
    #[must_use]
    pub fn with_at_once(self, at_once: u8) -> Self {
        Self { at_once, ..self }
    }

    async fn ask(&self, input: &ReviewInput) -> Result<Verdict, ReviewError> {
        let failed = |what: &str, err: &dyn fmt::Display| ReviewError(format!("{what}: {err}"));
        let stream = TcpStream::connect(&self.authority)
            .await
            .map_err(|e| failed("cannot reach the reviewer", &e))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| failed("cannot reach the reviewer", &e))?;
        // The driver ends with this future, whatever ends it.
        let _driver = AbortOnDrop(tokio::spawn(connection));
        let mut request = Request::post(self.path.as_str())
            .header(header::HOST, self.authority.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json");
        if let Some(token) = &self.token {
            request = request.header(header::AUTHORIZATION, token.clone());
        }
        let request = request
            .body(Full::new(Bytes::from(self.body(input))))
            .map_err(|e| failed("cannot build the request", &e))?;
        let response = sender
            .send_request(request)
            .await
            .map_err(|e| failed("the reviewer did not answer", &e))?;
        if response.status() != StatusCode::OK {
            return Err(ReviewError(format!(
                "the reviewer answered {}",
                response.status().as_u16()
            )));
        }
        let body = Limited::new(response.into_body(), MAX_ANSWER_LEN)
            .collect()
            .await
            .map_err(|e| {
                if e.is::<http_body_util::LengthLimitError>() {
                    ReviewError(format!("the answer is over {MAX_ANSWER_LEN} bytes"))
                } else {
                    failed("the answer broke off", &e)
                }
            })?
            .to_bytes();
        verdict(&body)
    }

    /// The request body for `input`.
    fn body(&self, input: &ReviewInput) -> Vec<u8> {
        let comment = json!({ "text": input.text, "language": input.language });
        let messages = json!([
            { "role": "system", "content": SYSTEM },
            { "role": "user", "content": comment.to_string() },
        ]);
        let model = Value::from(self.model.as_str());
        let schema = answer_schema();
        format!(
            r#"{{"model":{model},"messages":{messages},"temperature":0,"max_tokens":{MAX_TOKENS},"response_format":{{"type":"json_schema","json_schema":{{"name":"review","strict":true,"schema":{schema}}}}}}}"#
        )
        .into_bytes()
    }
}

/// The schema of a valid answer: a pass without a reason, or a rephrase or
/// a hold with one.
///
/// It is text, because a [`Value`] sorts its keys and a server makes the
/// model write the fields in the order the schema lists them. With `reason`
/// first, a model has to name a reason before it has judged the comment,
/// and then finds fault with fair ones.
fn answer_schema() -> String {
    let shape = |verdicts: &str, reasons: Value| {
        format!(
            r#"{{"type":"object","properties":{{"verdict":{{"enum":{verdicts}}},"reason":{{"enum":{reasons}}}}},"required":["verdict","reason"],"additionalProperties":false}}"#
        )
    };
    let pass = shape(r#"["pass"]"#, json!([null]));
    let codes = ReviewReason::ALL.map(ReviewReason::code);
    let stop = shape(r#"["rephrase","hold"]"#, json!(codes));
    format!(r#"{{"anyOf":[{pass},{stop}]}}"#)
}

impl CommentReviewer for HttpReviewer {
    fn review<'a>(&'a self, input: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(self.ask(input))
    }

    fn at_once(&self) -> u8 {
        self.at_once
    }
}

impl fmt::Debug for HttpReviewer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpReviewer")
            .field("authority", &self.authority)
            .field("path", &self.path)
            .field("model", &self.model)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("at_once", &self.at_once)
            .finish()
    }
}

/// The fields of a chat completion the reviewer reads; it ignores the
/// others.
#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

/// The model's answer: both fields, no others, each once.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    verdict: String,
    // Without `deserialize_with`, serde would take a missing field as null.
    #[serde(deserialize_with = "Option::deserialize")]
    reason: Option<String>,
}

/// The verdict a completion `body` holds, or why it holds none. No error
/// quotes the body.
fn verdict(body: &[u8]) -> Result<Verdict, ReviewError> {
    let refused = |why: &str| ReviewError(why.to_owned());
    let completion: Completion =
        serde_json::from_slice(body).map_err(|_| refused("the answer is not a chat completion"))?;
    let [choice] = completion.choices.as_slice() else {
        return Err(refused("the answer does not hold exactly one choice"));
    };
    if choice.finish_reason.as_deref() != Some("stop") {
        return Err(refused("the model did not finish its answer"));
    }
    let outside = || refused("the model's answer is outside the closed set");
    let content = choice.message.content.as_deref().ok_or_else(outside)?;
    let answer: Answer = serde_json::from_str(content).map_err(|_| outside())?;
    let reason = match answer.reason.as_deref() {
        None => None,
        Some(code) => Some(ReviewReason::from_code(code).ok_or_else(outside)?),
    };
    match (answer.verdict.as_str(), reason) {
        ("pass", None) => Ok(Verdict::Pass),
        ("rephrase", Some(reason)) => Ok(Verdict::Rephrase(reason)),
        ("hold", Some(reason)) => Ok(Verdict::Hold(reason)),
        _ => Err(outside()),
    }
}

/// Aborts a task when dropped. A dropped [`tokio::task::JoinHandle`]
/// detaches its task instead.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
