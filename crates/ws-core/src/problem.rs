//! The one error response shape of the HTTP API: RFC 9457 problem details.

use std::num::NonZeroU32;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_protocol::UnixTime;

/// The media type of a [`Problem`] body.
pub const PROBLEM_JSON: &str = "application/problem+json";

/// The `type` of a problem that adds nothing beyond its HTTP status.
const ABOUT_BLANK: &str = "about:blank";

/// An error response body as defined by RFC 9457.
///
/// Every error the API returns uses this shape, so clients need one error
/// parser. As a response it carries its own status code and the
/// `application/problem+json` content type.
///
/// [`Problem::new`] creates an `about:blank` problem whose title is the
/// standard reason phrase of the status, as RFC 9457 asks for that type. A
/// module that needs clients to tell problems apart by more than the status
/// sets its own `type` URI with [`Problem::with_type`], or a stable `code`
/// with [`Problem::with_code`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(
    description = "An error response as defined by RFC 9457. Every error response of the API \
                   has this shape and the media type application/problem+json.",
    example = json!({
        "type": "about:blank",
        "title": "Service Unavailable",
        "status": 503,
        "detail": "The database is not reachable."
    }),
)]
pub struct Problem {
    /// A URI that identifies the problem type. `about:blank` means the
    /// problem is described by its status alone.
    #[serde(rename = "type")]
    #[schema(rename = "type", default = "about:blank", value_type = String)]
    problem_type: Box<str>,
    /// A short summary of the problem type. It does not change from one
    /// occurrence to the next.
    // This and the members below are boxed strings, so that a `Result`
    // with a problem stays small.
    #[schema(value_type = String)]
    title: Box<str>,
    /// The HTTP status code of the response.
    #[schema(minimum = 100, maximum = 599)]
    status: u16,
    /// An explanation of this occurrence, meant for a human.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    detail: Option<Box<str>>,
    /// A URI that identifies this occurrence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // No module sets it, so it pays with a second box for the room of
    // `accounts`: clippy refuses an error of 128 bytes.
    #[schema(value_type = Option<String>)]
    instance: Option<Box<Box<str>>>,
    /// A stable, machine-readable error code, such as `bad_signature`. An
    /// extension member in the sense of RFC 9457. The identity module uses
    /// the error codes of `docs/protocol/identity.md` here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "bad_signature", pattern = "^[a-z][a-z0-9_]*$")]
    code: Option<Box<str>>,
    /// A JSON Pointer (RFC 6901) to the member of the request body that
    /// caused the problem, such as `/handle`. An extension member in the
    /// sense of RFC 9457. Set only when one member of the body is at fault.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "/handle")]
    pointer: Option<Box<str>>,
    /// The index of the block of a post that caused the problem, counted
    /// from 0. An extension member in the sense of RFC 9457, as section
    /// 12.1 of `docs/protocol/posts.md` defines it. Set only when one block
    /// is at fault.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 0, example = 2)]
    block: Option<u32>,
    /// The content ids of the objects that caused the problem, as 66
    /// lowercase hex digits each, in the order of the request. An
    /// extension member in the sense of RFC 9457. The media module sets it
    /// when the objects of a media manifest fail the publish gate of
    /// section 8 of `docs/protocol/storage.md`, so that the app knows
    /// which objects to upload again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    objects: Option<Box<Names>>,
    /// The accounts that caused the problem, as 32 lowercase hex digits each.
    /// An extension member in the sense of RFC 9457. The messaging module sets
    /// it with `not_reachable` and `account_left`, so that a client can do
    /// without them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    accounts: Option<Box<Names>>,
    /// Until when the refusal holds, in seconds since the Unix epoch. An
    /// extension member, set with the codes `account_suspended`,
    /// `reports_set_aside` and `project_opens_later`.
    // 32 bits reach the year 2106, and with the niche of `NonZeroU32` a
    // problem stays as small as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<u64>, example = 1_767_225_600)]
    until: Option<NonZeroU32>,
}

/// The `objects` or the `accounts` member, boxed in [`Problem`] so that a
/// problem stays small enough to return by value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct Names(Vec<String>);

impl Problem {
    /// An `about:blank` problem for `status`, titled with its reason phrase.
    pub fn new(status: StatusCode) -> Self {
        Self {
            problem_type: ABOUT_BLANK.into(),
            title: status.canonical_reason().unwrap_or("Error").into(),
            status: status.as_u16(),
            detail: None,
            instance: None,
            code: None,
            pointer: None,
            block: None,
            objects: None,
            accounts: None,
            until: None,
        }
    }

    /// Sets the problem type URI and its title.
    pub fn with_type(mut self, problem_type: impl Into<String>, title: impl Into<String>) -> Self {
        self.problem_type = problem_type.into().into_boxed_str();
        self.title = title.into().into_boxed_str();
        self
    }

    /// Sets the human-readable explanation of this occurrence. It is sent to
    /// the client, so it must not contain secrets or internal details.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into().into_boxed_str());
        self
    }

    /// Sets the URI that identifies this occurrence.
    pub fn with_instance(mut self, instance: impl Into<String>) -> Self {
        self.instance = Some(Box::new(instance.into().into_boxed_str()));
        self
    }

    /// Sets the machine-readable error code. Clients tell problems apart by
    /// it, so a code must never change its meaning. Use lowercase ASCII
    /// letters, digits and `_`.
    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into().into_boxed_str());
        self
    }

    /// Sets the JSON Pointer (RFC 6901) to the member of the request body
    /// that caused the problem, such as `/handle`. The root of the body is
    /// the empty pointer.
    pub fn with_pointer(mut self, pointer: impl Into<String>) -> Self {
        self.pointer = Some(pointer.into().into_boxed_str());
        self
    }

    /// Sets the index of the block of a post that caused the problem,
    /// counted from 0.
    pub fn with_block(mut self, block: u32) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the content ids of the objects that caused the problem, in
    /// their text form.
    pub fn with_objects(mut self, objects: Vec<String>) -> Self {
        self.objects = Some(Box::new(Names(objects)));
        self
    }

    /// Sets the accounts that caused the problem, in their text form.
    pub fn with_accounts(mut self, accounts: Vec<String>) -> Self {
        self.accounts = Some(Box::new(Names(accounts)));
        self
    }

    /// Sets until when the refusal holds. A time after the year 2106 is left out.
    pub fn with_until(mut self, until: UnixTime) -> Self {
        self.until = u32::try_from(until.as_secs())
            .ok()
            .and_then(NonZeroU32::new);
        self
    }

    /// The problem type URI.
    pub fn problem_type(&self) -> &str {
        &self.problem_type
    }

    /// The title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The HTTP status. A status that is not a valid code, which only a
    /// deserialized problem can hold, reads as 500.
    pub fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }

    /// The explanation of this occurrence, if any.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// The URI of this occurrence, if any.
    pub fn instance(&self) -> Option<&str> {
        self.instance.as_deref().map(|uri| &**uri)
    }

    /// The machine-readable error code, if any.
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// The JSON Pointer to the member of the body at fault, if any.
    pub fn pointer(&self) -> Option<&str> {
        self.pointer.as_deref()
    }

    /// The index of the block at fault, if one is.
    pub fn block(&self) -> Option<u32> {
        self.block
    }

    /// The content ids of the objects at fault, if any.
    pub fn objects(&self) -> Option<&[String]> {
        self.objects.as_deref().map(|objects| objects.0.as_slice())
    }

    /// The accounts at fault, if any.
    pub fn accounts(&self) -> Option<&[String]> {
        self.accounts
            .as_deref()
            .map(|accounts| accounts.0.as_slice())
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = self.status();
        let mut response = (status, axum::Json(self)).into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_the_rfc_9457_members() -> Result<(), serde_json::Error> {
        let problem = Problem::new(StatusCode::CONFLICT)
            .with_type("https://example.org/problems/taken", "Name taken")
            .with_detail("The name is in use.")
            .with_instance("/posts/1")
            .with_code("name_taken")
            .with_pointer("/name")
            .with_block(2)
            .with_objects(vec!["01ab".to_owned()])
            .with_accounts(vec!["02cd".to_owned()]);
        assert_eq!(problem.pointer(), Some("/name"));
        assert_eq!(problem.block(), Some(2));
        assert_eq!(problem.objects(), Some(&["01ab".to_owned()][..]));
        assert_eq!(problem.accounts(), Some(&["02cd".to_owned()][..]));
        assert_eq!(
            serde_json::to_value(&problem)?,
            serde_json::json!({
                "type": "https://example.org/problems/taken",
                "title": "Name taken",
                "status": 409,
                "detail": "The name is in use.",
                "instance": "/posts/1",
                "code": "name_taken",
                "pointer": "/name",
                "block": 2,
                "objects": ["01ab"],
                "accounts": ["02cd"],
            })
        );
        assert_eq!(
            serde_json::to_value(Problem::new(StatusCode::BAD_REQUEST))?,
            serde_json::json!({"type": "about:blank", "title": "Bad Request", "status": 400})
        );
        Ok(())
    }
}
