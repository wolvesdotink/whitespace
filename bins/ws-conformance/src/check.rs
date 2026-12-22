//! The checks and their runner.

use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::http::{
    LeaseBatch, LeaseBatchAnswer, LeaseResult, ProviderDescription, encode_grant_header,
};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, MediaType, ObjectState, ProviderId, UnixTime,
    UploadGrant, UploadGrantFields,
};

use crate::client::{Client, Response};
use crate::expect::{self, Checked, differs};

/// The result of one check.
#[derive(Debug, Clone)]
pub struct CheckResult {
    /// A short name for the check.
    pub name: &'static str,
    /// The section of the HTTP binding it holds to.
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

/// How long a grant is valid, in seconds: longer than a run takes.
const GRANT_LIFE: u64 = 900;

/// An error that says nothing about the provider, such as one of signing.
fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn object_path(id: ContentId) -> String {
    format!("/v1/objects/{}", id.to_text())
}

pub(crate) async fn run_all(suite: &Suite<'_>) -> Vec<CheckResult> {
    let mut out = Vec::new();
    // Each check runs in place, with `?` for the first thing that differs.
    macro_rules! check {
        ($name:expr, $section:expr, $check:block) => {{
            let checked: Checked = async { $check }.await;
            out.push(CheckResult {
                name: $name,
                section: $section,
                outcome: match checked {
                    Ok(()) => Outcome::Passed,
                    Err(reason) => Outcome::Failed { reason },
                },
            });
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
    fn grant(&self, upload: &Refused<'_>) -> Result<String, String> {
        let issued_at = UnixTime::from_secs(self.now.as_secs().saturating_sub(upload.age));
        let grant = UploadGrant::new(UploadGrantFields {
            id: GrantId::from_bytes(ws_crypto::random_bytes().map_err(text)?),
            account: ACCOUNT,
            device_key: KeyId::from_bytes([2; 32]),
            provider: upload.provider,
            object: ContentId::of(upload.granted),
            size: u64::try_from(upload.granted.len()).map_err(text)?,
            media_type: MediaType::Jpeg,
            issued_at,
            expires_at: issued_at.saturating_add(GRANT_LIFE),
        })
        .map_err(text)?;
        let grant = if upload.wrong_signer {
            let stranger = SigningKey::generate(SignatureAlgorithm::MlDsa65).map_err(text)?;
            grant.sign(&stranger)
        } else {
            grant.sign(self.grant_key)
        }
        .map_err(text)?;
        encode_grant_header(grant.as_bytes()).map_err(text)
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
        let grant = self.grant(&Refused {
            granted: bytes,
            wrong_signer: false,
            provider: self.provider,
            age: 0,
            sent: bytes,
        })?;
        let r = self.send(grant, bytes).await?;
        expect::status(&r, 204)?;
        expect::upload_cors(&r)
    }

    /// A batch of one lease on `object`, acknowledged with `expected`.
    async fn lease(&self, object: ContentId, expected: ObjectState) -> Checked {
        let lease = Lease::new(
            ACCOUNT,
            self.provider,
            ContentId::of(b"conformance-manifest"),
            self.now,
            self.now.saturating_add(3600),
            vec![object],
        )
        .and_then(|lease| lease.sign(self.grant_key))
        .map_err(text)?;
        let batch = LeaseBatch::new(vec![lease.as_bytes().to_vec()]).map_err(text)?;
        let headers = [("Content-Type", "application/vnd.whitespace.lease-batch")];
        let body = batch.to_bytes().map_err(text)?;
        let r = self.client.post("/v1/leases", body, &headers).await?;
        expect::status(&r, 200)?;
        expect::media_type(&r, "application/vnd.whitespace.lease-batch-answer")?;
        let answer = LeaseBatchAnswer::from_bytes(&r.body).map_err(text)?;
        // One result per lease, each for the lease at its position.
        answer.check_answers(&batch).map_err(text)?;
        match answer.results() {
            [LeaseResult::Acknowledged(ack)] if ack.states() == [expected] => Ok(()),
            [LeaseResult::Acknowledged(ack)] => Err(differs(
                format!("{expected:?}"),
                format!("{:?}", ack.states()),
            )),
            [LeaseResult::Refused(code)] => Err(differs(
                format!("{expected:?}"),
                format!("refused: {}", code.as_str()),
            )),
            results => Err(differs("1 result", results.len())),
        }
    }
}
