//! The checks and their runner.

use hyper::Method;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_fetch::{Trial, lease_result};
use ws_protocol::http::{LeaseBatch, LeaseResult, ProviderDescription};
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_GRANT_LIFETIME_SECS, UPLOAD_HOLD_SECS};
use ws_protocol::{AccountId, ContentId, ObjectState, ProviderId, UnixTime};

use crate::client::{Client, Response};
use crate::expect::{self, Checked, differs};

/// The result of one check.
#[derive(Debug, Clone)]
pub struct CheckResult {
    /// A short name for the check.
    pub name: &'static str,
    /// The section it holds to, of the HTTP binding unless it names the
    /// storage protocol.
    pub section: &'static str,
    /// Whether it passed and, if not, what differed.
    pub outcome: Outcome,
}

/// Whether a check passed or failed.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// The provider answered as the binding says.
    Passed,
    /// The provider's answer differed from the binding.
    Failed {
        /// What differed.
        reason: String,
    },
}

/// The provider under test and what the suite signs with.
pub(crate) struct Suite<'a> {
    pub(crate) client: Client,
    /// The hub grant key, which signs grants and leases.
    pub(crate) grant_key: &'a SigningKey,
    /// The provider id the description names.
    pub(crate) provider: ProviderId,
    pub(crate) now: UnixTime,
}

/// The account of every grant and lease.
const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);

/// An error that says nothing about the provider, such as one of signing.
fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

const UPLOADS: &str = "/v1/uploads";

fn object_path(id: ContentId) -> String {
    format!("/v1/objects/{}", id.to_text())
}

fn result(name: &'static str, section: &'static str, checked: Checked) -> CheckResult {
    let outcome = match checked {
        Ok(()) => Outcome::Passed,
        Err(reason) => Outcome::Failed { reason },
    };
    CheckResult {
        name,
        section,
        outcome,
    }
}

pub(crate) async fn run_all(suite: &Suite<'_>) -> Vec<CheckResult> {
    let mut out = Vec::new();
    // Each check runs in place, with `?` for the first thing that differs.
    macro_rules! check {
        ($name:expr, $section:expr, $check:block) => {{
            let checked: Checked = async { $check }.await;
            out.push(result($name, $section, checked));
        }};
    }
    let c = &suite.client;

    check!("provider description", "3.2, 3.3", {
        let r = c.get("/provider").await?;
        expect::status(&r, 200)?;
        expect::media_type(&r, "application/vnd.whitespace.provider-description")?;
        // The parser refuses versions out of order and limits outside the
        // protocol's.
        let description = ProviderDescription::from_bytes(&r.body).map_err(text)?;
        if description.provider() != suite.provider {
            return Err("the provider id changed".into());
        }
        if !description.versions().contains(&1) {
            return Err(differs(
                "version 1",
                format!("{:?}", description.versions()),
            ));
        }
        Ok(())
    });

    let object: Vec<u8> = (0u8..=255).cycle().take(5000).collect();
    let id = ContentId::of(&object);
    let path = &object_path(id);
    let etag = &expect::etag(id);
    let mut uploaded = false;
    check!("upload under a valid grant", "5", {
        suite.upload(&object).await?;
        uploaded = true;
        Ok(())
    });
    // A check that needs the object fails without it.
    macro_rules! check_object {
        ($name:expr, $section:expr, $check:block) => {
            check!($name, $section, {
                if !uploaded {
                    return Err("not run: the upload failed".into());
                }
                $check
            })
        };
    }
    check_object!("second upload of the same bytes converges", "5", {
        suite.upload(&object).await
    });

    // What the grant is for, who signs it, how old it is, and the bytes
    // that are sent under it.
    let mut other_provider = *suite.provider.as_bytes();
    for byte in &mut other_provider {
        *byte = !*byte;
    }
    let refused = Refused {
        granted: &object,
        wrong_signer: false,
        provider: suite.provider,
        age: 0,
        sent: &object,
    };
    for (name, section, upload, status, code) in [
        (
            "upload refused: wrong signer",
            "5.3, 9",
            Refused {
                wrong_signer: true,
                ..refused
            },
            403,
            "wrong_signer",
        ),
        (
            "upload refused: expired grant",
            "5.3, 9",
            Refused {
                age: 2000,
                ..refused
            },
            403,
            "expired",
        ),
        (
            "upload refused: body longer than grant size",
            "5.4, 9",
            Refused {
                granted: &[0; 100],
                sent: &[0; 200],
                ..refused
            },
            422,
            "size_mismatch",
        ),
        (
            "upload refused: body shorter than grant size",
            "5.4, 9",
            Refused {
                granted: &[0; 200],
                sent: &[0; 100],
                ..refused
            },
            422,
            "size_mismatch",
        ),
        (
            "upload refused: hash mismatch",
            "5.4, 9",
            Refused {
                granted: &[42; 100],
                sent: &[99; 100],
                ..refused
            },
            422,
            "hash_mismatch",
        ),
        (
            "upload refused: wrong provider",
            "5.3, 9",
            Refused {
                provider: ProviderId::from_bytes(other_provider),
                ..refused
            },
            403,
            "wrong_provider",
        ),
    ] {
        check!(name, section, {
            let grant = suite.grant(&upload)?;
            expect::problem(&suite.send(grant, upload.sent).await?, status, code)
        });
    }

    check_object!("download returns the uploaded bytes", "8", {
        let r = c.get(path).await?;
        expect::status(&r, 200)?;
        expect::body(&r, &object)
    });
    check_object!("download headers", "8.3", {
        let r = c.get(path).await?;
        expect::status(&r, 200)?;
        expect::object_headers(&r, object.len(), id)
    });
    check_object!("HEAD gives the headers of the GET", "8.1", {
        let (get, head) = (c.get(path).await?, c.head(path).await?);
        expect::status(&get, 200)?;
        expect::status(&head, 200)?;
        expect::body(&head, b"")?;
        for name in [
            "content-length",
            "content-type",
            "etag",
            "accept-ranges",
            "cache-control",
            "x-content-type-options",
            "content-security-policy",
            "access-control-allow-origin",
            "access-control-expose-headers",
            "cross-origin-resource-policy",
        ] {
            if head.header(name) != get.header(name) {
                return Err(differs(
                    format!("{name}: {:?}", get.header(name)),
                    format!("{:?}", head.header(name)),
                ));
            }
        }
        Ok(())
    });
    let end = object.len();
    let last = end.saturating_sub(1);
    check_object!("range: bytes=first-last", "8.2, 8.3", {
        let r = c.get_with(path, &[("Range", "bytes=0-9")]).await?;
        expect::part(&r, &object, 0, 9, id)
    });
    check_object!("range: bytes=first-", "8.2, 8.3", {
        let first = end.saturating_sub(10);
        let range = format!("bytes={first}-");
        let r = c.get_with(path, &[("Range", &range)]).await?;
        expect::part(&r, &object, first, last, id)
    });
    check_object!("range: suffix bytes=-N", "8.2, 8.3", {
        let r = c.get_with(path, &[("Range", "bytes=-5")]).await?;
        // A provider without suffix ranges ignores the header.
        if r.status == hyper::StatusCode::OK {
            expect::body(&r, &object)?;
            return expect::object_headers(&r, end, id);
        }
        expect::part(&r, &object, end.saturating_sub(5), last, id)
    });
    check_object!("range: unsatisfiable", "8.2", {
        let range = format!("bytes={end}-");
        let r = c.get_with(path, &[("Range", &range)]).await?;
        expect::object_problem(&r, 416, "range_not_satisfiable")?;
        expect::token(&r, "content-range", &format!("bytes */{end}"))
    });
    check_object!("conditional: If-None-Match", "8, 8.1, 3.4", {
        let r = c.get_with(path, &[("If-None-Match", etag)]).await?;
        expect::status(&r, 304)?;
        expect::body(&r, b"")?;
        // RFC 9110 section 15.4.5: a 304 carries the ETag of the 200.
        expect::header(&r, "etag", etag)?;
        expect::no_store(&r)?;
        expect::object_cors(&r)?;
        let r = c.get_with(path, &[("If-None-Match", "\"other\"")]).await?;
        expect::status(&r, 200)
    });
    check_object!("conditional: If-Match", "8, 9", {
        let r = c.get_with(path, &[("If-Match", etag)]).await?;
        expect::status(&r, 200)?;
        expect::body(&r, &object)?;
        let r = c.get_with(path, &[("If-Match", "\"other\"")]).await?;
        expect::object_problem(&r, 412, "precondition_failed")
    });

    let absent = object_path(ContentId::of(b"never-uploaded-conformance-check"));
    check!("not found: never uploaded", "8.4", {
        expect::object_problem(&c.get(&absent).await?, 404, "not_found")?;
        expect::object_problem_head(&c.head(&absent).await?, 404)
    });
    check!("malformed content id in path", "8.1, 9", {
        let malformed = "/v1/objects/not-a-valid-id";
        expect::object_problem(&c.get(malformed).await?, 400, "malformed")?;
        expect::object_problem_head(&c.head(malformed).await?, 400)?;
        // A well-formed id with an algorithm byte of no known hash.
        let algorithm = absent.replacen("/01", "/02", 1);
        let r = c.get(&algorithm).await?;
        expect::object_problem(&r, 400, "unsupported_algorithm")
    });

    check_object!("lease batch for uploaded object", "6, 6.3", {
        suite.lease(id, ObjectState::Present).await
    });
    check!("lease batch for absent object", "6, 6.3", {
        let id = ContentId::of(b"never-uploaded-lease-conformance");
        suite.lease(id, ObjectState::Absent).await
    });

    check!("CORS preflight on upload", "3.4", {
        let asked = "Whitespace-Grant, Content-Type";
        let r = c.preflight("/v1/uploads", "POST", asked).await?;
        expect::status(&r, 204)?;
        expect::header(&r, "access-control-allow-origin", "*")?;
        expect::methods(&r, &["POST"])?;
        let allowed = ["Whitespace-Grant", "Content-Type"];
        expect::tokens(&r, "access-control-allow-headers", &allowed)
    });
    // A provider may take uploads in parts, and its preflight says so.
    let with_offset = "Whitespace-Grant, Content-Type, Whitespace-Upload-Offset";
    let takes_parts = c
        .preflight("/v1/uploads", "POST", with_offset)
        .await
        .is_ok_and(|r| {
            let allowed = ["Whitespace-Upload-Offset"];
            expect::tokens(&r, "access-control-allow-headers", &allowed).is_ok()
        });
    if takes_parts {
        check!("upload in parts", "5.8", { suite.in_parts().await });
    }
    check!("CORS preflight on object", "3.4", {
        let r = c.preflight(&absent, "GET", "Range").await?;
        expect::status(&r, 204)?;
        expect::header(&r, "access-control-allow-origin", "*")?;
        expect::methods(&r, &["GET", "HEAD"])?;
        expect::tokens(&r, "access-control-allow-headers", &["Range"])
    });
    check!("CORS headers on answers", "3.4", {
        let r = c.get("/provider").await?;
        expect::header(&r, "access-control-allow-origin", "*")?;
        let no_grant = [("Content-Type", "application/octet-stream")];
        expect::upload_cors(&c.post("/v1/uploads", vec![], &no_grant).await?)?;
        expect::object_cors(&c.get(&absent).await?)
    });

    check!("unknown path", "9", {
        expect::problem(&c.get("/v1/nonexistent").await?, 404, "not_found")
    });
    check!("unknown protocol version", "3.3, 9", {
        let r = c.get("/v99/objects/something").await?;
        expect::problem(&r, 404, "unknown_protocol_version")
    });
    out
}

/// How long after its grant an upload is held at most, in seconds.
const HELD_SECS: u64 = MAX_GRANT_LIFETIME_SECS + UPLOAD_HOLD_SECS;

/// How long the story of a check lasts, in seconds: longer than
/// [`HELD_SECS`] and the skew, so that its lease alone keeps it in the end.
const STORY_SECS: u64 = 8 * 3600;

/// The checks that move the provider clock. Each first sets the time it
/// begins at, so it runs whole after one that stopped early. If the provider
/// refuses the first upload, the clock stays as it is: the provider may be
/// one in use, which does not trust the suite's key.
pub(crate) async fn run_with_clock(
    mut suite: Suite<'_>,
    set_clock: impl AsyncFn(UnixTime) -> Result<(), String>,
) -> Vec<CheckResult> {
    let results = |[unleased, story, late]: [Checked; 3]| {
        vec![
            result(
                "an upload nobody leases ends with its hold",
                "storage 10.3, 10.4",
                unleased,
            ),
            result(
                "a story is served until its expiry and not after",
                "storage 10.4, 17.1",
                story,
            ),
            result(
                "a lease brings back nothing that ended",
                "storage 10.4",
                late,
            ),
        ]
    };
    let object = [1; 1000];
    if let Err(reason) = suite.upload(&object).await {
        let not_run = || Err("not run: the first upload failed".into());
        return results([Err(reason), not_run(), not_run()]);
    }
    let over = suite
        .now
        .saturating_add(HELD_SECS)
        .saturating_add(MAX_CLOCK_SKEW_SECS);
    let unleased = async {
        suite.served(&object).await?;
        set_clock(over).await?;
        suite.ended(&object).await
    }
    .await;

    suite.now = over;
    let object = [2; 3000];
    let expiry = suite.now.saturating_add(STORY_SECS);
    let gone = expiry.saturating_add(MAX_CLOCK_SKEW_SECS);
    let story = async {
        set_clock(over).await?;
        suite.upload(&object).await?;
        let lease = suite.trial().lease_until(ContentId::of(&object), expiry);
        let lease = lease.map_err(text)?;
        suite.deliver(&lease, ObjectState::Present).await?;
        // The upload's own hold is over.
        set_clock(suite.now.saturating_add(HELD_SECS + MAX_CLOCK_SKEW_SECS)).await?;
        suite.served(&object).await?;
        set_clock(expiry).await?;
        suite.served(&object).await?;
        set_clock(gone).await?;
        suite.ended(&object).await
    }
    .await;

    suite.now = gone;
    let late = async {
        set_clock(gone).await?;
        let id = ContentId::of(&object);
        suite.lease(id, ObjectState::Absent).await?;
        suite.ended(&object).await
    }
    .await;
    results([unleased, story, late])
}

/// An upload and its grant, which differ in one point from what the
/// provider takes.
#[derive(Clone, Copy)]
struct Refused<'a> {
    /// The bytes the grant names.
    granted: &'a [u8],
    /// Whether a new key signs in place of the hub grant key.
    wrong_signer: bool,
    /// The provider the grant is for.
    provider: ProviderId,
    /// How many seconds ago the grant was issued.
    age: u64,
    /// The bytes sent.
    sent: &'a [u8],
}

impl Suite<'_> {
    fn trial(&self) -> Trial<'_> {
        Trial {
            grant_key: self.grant_key,
            provider: self.provider,
            account: ACCOUNT,
            now: self.now,
        }
    }

    fn grant(&self, upload: &Refused<'_>) -> Result<String, String> {
        let trial = Trial {
            provider: upload.provider,
            now: UnixTime::from_secs(self.now.as_secs().saturating_sub(upload.age)),
            ..self.trial()
        };
        if upload.wrong_signer {
            let stranger = SigningKey::generate(SignatureAlgorithm::MlDsa65).map_err(text)?;
            Trial {
                grant_key: &stranger,
                ..trial
            }
            .grant(upload.granted)
        } else {
            trial.grant(upload.granted)
        }
        .map_err(text)
    }

    async fn send(&self, grant: String, bytes: &[u8]) -> Result<Response, String> {
        let headers = [
            ("Whitespace-Grant", grant.as_str()),
            ("Content-Type", "application/octet-stream"),
        ];
        self.client
            .post("/v1/uploads", bytes.to_vec(), &headers)
            .await
    }

    /// An upload the provider takes.
    async fn upload(&self, bytes: &[u8]) -> Checked {
        let grant = self.trial().grant(bytes).map_err(text)?;
        let r = self.send(grant, bytes).await?;
        expect::status(&r, 204)?;
        expect::upload_cors(&r)
    }

    /// An upload in two parts, with a part between them at the wrong place,
    /// and one that is given up.
    async fn in_parts(&self) -> Checked {
        let (first, last) = ([1; 2000].as_slice(), [2; 1000].as_slice());
        let bytes = [first, last].concat();
        let grant = self.trial().grant(&bytes).map_err(text)?;
        let send = async |method: Method, part: Option<(&str, &[u8])>| {
            let mut headers = vec![("Whitespace-Grant", grant.as_str())];
            let mut body = None;
            if let Some((offset, bytes)) = part {
                headers.push(("Whitespace-Upload-Offset", offset));
                headers.push(("Content-Type", "application/octet-stream"));
                body = Some(bytes.to_vec());
            }
            self.client.request(method, UPLOADS, body, &headers).await
        };
        let reached = |r: &Response, offset: &str| {
            let name = "Whitespace-Upload-Offset";
            expect::header(r, "access-control-allow-origin", "*")?;
            expect::tokens(r, "access-control-expose-headers", &[name])?;
            expect::header(r, name, offset)
        };
        let r = send(Method::POST, Some(("0", first))).await?;
        expect::status(&r, 202)?;
        reached(&r, "2000")?;
        let r = send(Method::POST, Some(("1999", last))).await?;
        expect::problem(&r, 409, "offset_mismatch")?;
        reached(&r, "2000")?;
        let r = send(Method::DELETE, None).await?;
        expect::status(&r, 204)?;
        let r = send(Method::HEAD, None).await?;
        expect::status(&r, 204)?;
        reached(&r, "0")?;
        let r = send(Method::POST, Some(("0", first))).await?;
        expect::status(&r, 202)?;
        let r = send(Method::POST, Some(("2000", last))).await?;
        expect::status(&r, 204)?;
        self.served(&bytes).await
    }

    async fn served(&self, bytes: &[u8]) -> Checked {
        let r = self.client.get(&object_path(ContentId::of(bytes))).await?;
        expect::status(&r, 200)
    }

    async fn ended(&self, bytes: &[u8]) -> Checked {
        let r = self.client.get(&object_path(ContentId::of(bytes))).await?;
        expect::object_problem(&r, 404, "not_found")
    }

    /// A batch of one lease on `object`, acknowledged with `expected`.
    async fn lease(&self, object: ContentId, expected: ObjectState) -> Checked {
        let batch = self.trial().lease(object).map_err(text)?;
        self.deliver(&batch, expected).await
    }

    /// The same for `batch`, which holds one lease.
    async fn deliver(&self, batch: &LeaseBatch, expected: ObjectState) -> Checked {
        let headers = [("Content-Type", "application/vnd.whitespace.lease-batch")];
        let body = batch.to_bytes().map_err(text)?;
        let r = self.client.post("/v1/leases", body, &headers).await?;
        expect::status(&r, 200)?;
        expect::media_type(&r, "application/vnd.whitespace.lease-batch-answer")?;
        match lease_result(&r.body, batch).map_err(text)? {
            LeaseResult::Acknowledged(ack) if ack.states() == [expected] => Ok(()),
            LeaseResult::Acknowledged(ack) => Err(differs(
                format!("{expected:?}"),
                format!("{:?}", ack.states()),
            )),
            LeaseResult::Refused(code) => Err(differs(
                format!("{expected:?}"),
                format!("refused: {}", code.as_str()),
            )),
        }
    }
}
