//! Conformance checks and their runner.

use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::http::{
    LeaseBatch, LeaseBatchAnswer, LeaseResult, ProviderDescription, encode_grant_header,
};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, MediaType, ObjectState, ProviderId, UnixTime,
    UploadGrant, UploadGrantFields,
};

use crate::SuiteKeys;
use crate::client::{Client, Response};

/// The result of one check.
#[derive(Debug, Clone)]
pub struct CheckResult {
    /// A short name for the check.
    pub name: String,
    /// The section of the HTTP binding it holds to.
    pub section: String,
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

impl CheckResult {
    fn pass(name: &str, section: &str) -> Self {
        Self {
            name: name.into(),
            section: section.into(),
            outcome: Outcome::Passed,
        }
    }
    pub(crate) fn fail(name: &str, section: &str, reason: &str) -> Self {
        Self {
            name: name.into(),
            section: section.into(),
            outcome: Outcome::Failed {
                reason: reason.into(),
            },
        }
    }
}

fn e(exp: &str, got: &str) -> String {
    format!("expected {exp}, got {got}")
}

fn grant(
    key: &SigningKey,
    prov: ProviderId,
    bytes: &[u8],
    now: UnixTime,
    life: u64,
) -> Result<Vec<u8>, String> {
    let id: [u8; 16] = ws_crypto::random_bytes().map_err(|x| format!("{x}"))?;
    let g = UploadGrant::new(UploadGrantFields {
        id: GrantId::from_bytes(id),
        account: AccountId::from_bytes([1; 16]),
        device_key: KeyId::from_bytes([2; 32]),
        provider: prov,
        object: ContentId::of(bytes),
        size: u64::try_from(bytes.len()).map_err(|x| format!("{x}"))?,
        media_type: MediaType::Jpeg,
        issued_at: now,
        expires_at: now.saturating_add(life),
    })
    .map_err(|x| format!("{x}"))?
    .sign(key)
    .map_err(|x| format!("{x}"))?;
    Ok(g.as_bytes().to_vec())
}

fn lease(keys: &SuiteKeys<'_>, objects: &[ContentId], now: UnixTime) -> Result<Vec<u8>, String> {
    let l = Lease::new(
        AccountId::from_bytes([1; 16]),
        keys.provider_id,
        ContentId::of(b"conformance-manifest"),
        now,
        now.saturating_add(3600),
        objects.to_vec(),
    )
    .map_err(|x| format!("{x}"))?
    .sign(keys.grant_key)
    .map_err(|x| format!("{x}"))?;
    Ok(l.as_bytes().to_vec())
}

async fn upload(c: &Client, g: &[u8], bytes: &[u8]) -> Result<Response, String> {
    let enc = encode_grant_header(g).map_err(|x| format!("{x}"))?;
    c.post(
        "/v1/uploads",
        bytes.to_vec(),
        &[
            ("Whitespace-Grant", &enc),
            ("Content-Type", "application/octet-stream"),
        ],
    )
    .await
}

fn problem(r: &Response, status: u16, code: &str, obj: bool, head: bool) -> Result<(), String> {
    if r.status.as_u16() != status {
        return Err(e(&status.to_string(), &r.status.to_string()));
    }
    if head {
        if !r.body.is_empty() {
            return Err(e("empty body on HEAD", "body present"));
        }
        if obj {
            need_tokens(r, "cache-control", &["no-store"])?;
        }
        return Ok(());
    }
    media_type(r, "application/problem+json")?;
    let v: serde_json::Value =
        serde_json::from_slice(&r.body).map_err(|x| e("valid JSON", &format!("{x}")))?;
    let gt = v.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if gt != "about:blank" {
        return Err(e("type: about:blank", &format!("type: {gt}")));
    }
    if v.get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .is_empty()
    {
        return Err(e("title present", "title missing or empty"));
    }
    if v.get("status").and_then(|v| v.as_u64()).unwrap_or(0) != u64::from(status) {
        return Err(e(
            &format!("status: {status}"),
            &format!(
                "status: {}",
                v.get("status").and_then(|v| v.as_u64()).unwrap_or(0)
            ),
        ));
    }
    let gc = v.get("code").and_then(|v| v.as_str()).unwrap_or("");
    if gc != code {
        return Err(e(&format!("code: {code}"), &format!("code: {gc}")));
    }
    if obj {
        need_tokens(r, "cache-control", &["no-store"])?;
    }
    Ok(())
}

/// The media type of `Content-Type`, compared without case and without its
/// parameters, which RFC 9110 section 8.3.1 allows on any media type.
fn media_type(r: &Response, exp: &str) -> Result<(), String> {
    let want = format!("content-type: {exp}");
    match r.header("content-type") {
        Some(v)
            if v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case(exp) =>
        {
            Ok(())
        }
        Some(v) => Err(e(&want, &format!("content-type: {v}"))),
        None => Err(e(&want, "content-type: missing")),
    }
}

fn hdr_ci(r: &Response, n: &str, exp: &str) -> Result<(), String> {
    match r.header(n) {
        Some(v) if v.eq_ignore_ascii_case(exp) => Ok(()),
        Some(v) => Err(e(&format!("{n}: {exp}"), &format!("{n}: {v}"))),
        None => Err(e(&format!("{n}: {exp}"), &format!("{n}: missing"))),
    }
}

fn hdr(r: &Response, n: &str, exp: &str) -> Result<(), String> {
    match r.header(n) {
        Some(v) if v == exp => Ok(()),
        Some(v) => Err(e(&format!("{n}: {exp}"), &format!("{n}: {v}"))),
        None => Err(e(&format!("{n}: {exp}"), &format!("{n}: missing"))),
    }
}

fn has_token(header: &str, token: &str) -> bool {
    header
        .split(',')
        .any(|t| t.trim().eq_ignore_ascii_case(token))
}

fn need_tokens(r: &Response, h: &str, tokens: &[&str]) -> Result<(), String> {
    let v = r
        .header(h)
        .ok_or_else(|| e(&format!("{h} present"), "missing"))?;
    for t in tokens {
        if !has_token(v, t) {
            return Err(e(&format!("{h} includes {t}"), &format!("{h}: {v}")));
        }
    }
    Ok(())
}

fn obj_headers(r: &Response, len: usize, id: ContentId) -> Result<(), String> {
    let etag = format!("\"{}\"", id.to_text());
    hdr(r, "content-length", &len.to_string())?;
    media_type(r, MediaType::Jpeg.mime().unwrap_or(""))?;
    hdr(r, "etag", &etag)?;
    hdr_ci(r, "accept-ranges", "bytes")?;
    need_tokens(r, "cache-control", &["no-store"])?;
    hdr_ci(r, "x-content-type-options", "nosniff")?;
    hdr(r, "content-security-policy", "sandbox; default-src 'none'")?;
    obj_cors(r)?;
    hdr(r, "cross-origin-resource-policy", "cross-origin")
}

/// The headers of section 3.4 on every answer of the object endpoint.
fn obj_cors(r: &Response) -> Result<(), String> {
    hdr(r, "access-control-allow-origin", "*")?;
    need_tokens(
        r,
        "access-control-expose-headers",
        &["Content-Range", "Accept-Ranges", "ETag", "Retry-After"],
    )
}

/// The headers of section 3.4 on every answer of the upload endpoint.
fn upload_cors(r: &Response) -> Result<(), String> {
    hdr(r, "access-control-allow-origin", "*")?;
    need_tokens(r, "access-control-expose-headers", &["Retry-After"])
}

/// A 206 answer that holds `range` of the object, with the headers of section 8.3.
fn part(
    r: &Response,
    bytes: &[u8],
    range: std::ops::Range<usize>,
    id: ContentId,
) -> Result<(), String> {
    if r.status != hyper::StatusCode::PARTIAL_CONTENT {
        return Err(e("206", &r.status.to_string()));
    }
    let first = range.start;
    let last = range.end.checked_sub(1).ok_or("empty range")?;
    let want = bytes.get(range).ok_or("range outside the object")?;
    if r.body != want {
        return Err(e(
            &format!("bytes {first}-{last}"),
            &format!("{} other bytes", r.body.len()),
        ));
    }
    hdr_ci(
        r,
        "content-range",
        &format!("bytes {first}-{last}/{}", bytes.len()),
    )?;
    obj_headers(r, want.len(), id)
}

/// The methods of `Access-Control-Allow-Methods`. A method is case-sensitive
/// (RFC 9110 section 9.1).
fn need_methods(r: &Response, methods: &[&str]) -> Result<(), String> {
    let h = "access-control-allow-methods";
    let v = r
        .header(h)
        .ok_or_else(|| e(&format!("{h} present"), "missing"))?;
    for m in methods {
        if !v.split(',').any(|t| t.trim() == *m) {
            return Err(e(&format!("{h} includes {m}"), &format!("{h}: {v}")));
        }
    }
    Ok(())
}

fn other_prov(keys: &SuiteKeys<'_>) -> ProviderId {
    let mut b = *keys.provider_id.as_bytes();
    b[0] ^= 1;
    ProviderId::from_bytes(b)
}

fn opath(id: ContentId) -> String {
    format!("/v1/objects/{}", id.to_text())
}

fn rpt(out: &mut Vec<CheckResult>, n: &str, s: &str, r: Result<(), String>) {
    out.push(match r {
        Ok(()) => CheckResult::pass(n, s),
        Err(reason) => CheckResult::fail(n, s, &reason),
    });
}

/// Runs every check.
pub(crate) async fn run_all(c: &Client, keys: &SuiteKeys<'_>, now: UnixTime) -> Vec<CheckResult> {
    let mut out = Vec::new();
    rpt(
        &mut out,
        "provider description",
        "3.2, 3.3",
        check_desc(c, keys).await,
    );

    let bytes: Vec<u8> = (0u8..=255).cycle().take(5000).collect();
    let cid = ContentId::of(&bytes);
    let up_ok = match check_up(c, keys, &bytes, now).await {
        Ok(()) => {
            out.push(CheckResult::pass("upload under a valid grant", "5"));
            true
        }
        Err(r) => {
            out.push(CheckResult::fail("upload under a valid grant", "5", &r));
            false
        }
    };
    let nr: &str = "not run: the upload failed";

    macro_rules! need {
        ($n:expr,$s:expr,$x:expr) => {
            rpt(&mut out, $n, $s, if up_ok { $x } else { Err(nr.into()) });
        };
    }

    need!(
        "second upload of the same bytes converges",
        "5",
        check_up(c, keys, &bytes, now).await
    );

    // Upload refusals.
    if let Ok(refusals) = upload_refusals(c, keys, &bytes, now).await {
        for (n, s, r) in refusals {
            rpt(&mut out, n, s, r);
        }
    } else {
        rpt(
            &mut out,
            "upload refusals",
            "5.3, 5.4, 9",
            Err("grant signing failed".into()),
        );
    }

    // Downloads.
    need!(
        "download returns the uploaded bytes",
        "8",
        async {
            let r = c.get(&opath(cid)).await?;
            if r.status != hyper::StatusCode::OK {
                return Err(e("200", &r.status.to_string()));
            }
            if r.body != bytes {
                return Err(e(
                    &format!("{} bytes", bytes.len()),
                    &format!("{} bytes", r.body.len()),
                ));
            }
            Ok(())
        }
        .await
    );
    need!(
        "download headers",
        "8.3",
        async {
            let r = c.get(&opath(cid)).await?;
            if r.status != hyper::StatusCode::OK {
                return Err(e("200", &r.status.to_string()));
            }
            obj_headers(&r, bytes.len(), cid)
        }
        .await
    );
    need!(
        "HEAD gives the headers of the GET",
        "8.1",
        async {
            let p = opath(cid);
            let g = c.get(&p).await?;
            let h = c.head(&p).await?;
            if h.status != g.status {
                return Err(e(
                    &format!("status {}", g.status),
                    &format!("status {}", h.status),
                ));
            }
            if !h.body.is_empty() {
                return Err(e("empty body on HEAD", "body present"));
            }
            for k in [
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
                if h.header(k) != g.header(k) {
                    return Err(e(
                        &format!("{k}: {:?}", g.header(k)),
                        &format!("{k}: {:?}", h.header(k)),
                    ));
                }
            }
            Ok(())
        }
        .await
    );
    need!(
        "range: bytes=first-last",
        "8.2, 8.3",
        async {
            let r = c.get_with(&opath(cid), &[("Range", "bytes=0-9")]).await?;
            part(&r, &bytes, 0..10, cid)
        }
        .await
    );
    need!(
        "range: bytes=first-",
        "8.2, 8.3",
        async {
            let st = bytes.len().checked_sub(10).ok_or("too short")?;
            let r = c
                .get_with(&opath(cid), &[("Range", &format!("bytes={st}-"))])
                .await?;
            part(&r, &bytes, st..bytes.len(), cid)
        }
        .await
    );
    need!(
        "range: suffix bytes=-N",
        "8.2, 8.3",
        async {
            let r = c.get_with(&opath(cid), &[("Range", "bytes=-5")]).await?;
            // A provider without suffix ranges ignores the header.
            if r.status == hyper::StatusCode::OK {
                if r.body != bytes {
                    return Err(e("the whole object", "other bytes"));
                }
                return obj_headers(&r, bytes.len(), cid);
            }
            let st = bytes.len().checked_sub(5).ok_or("too short")?;
            part(&r, &bytes, st..bytes.len(), cid).map_err(|x| format!("200 or 206: {x}"))
        }
        .await
    );
    need!(
        "range: unsatisfiable",
        "8.2",
        async {
            let r = c
                .get_with(
                    &opath(cid),
                    &[("Range", &format!("bytes={}-", bytes.len()))],
                )
                .await?;
            if r.status.as_u16() != 416 {
                return Err(e("416", &r.status.to_string()));
            }
            hdr_ci(&r, "content-range", &format!("bytes */{}", bytes.len()))?;
            problem(&r, 416, "range_not_satisfiable", true, false)
        }
        .await
    );
    need!(
        "conditional: If-None-Match",
        "8, 8.1, 3.4",
        async {
            let p = opath(cid);
            let etag = format!("\"{}\"", cid.to_text());
            let r = c.get_with(&p, &[("If-None-Match", &etag)]).await?;
            if r.status != hyper::StatusCode::NOT_MODIFIED {
                return Err(e("304", &r.status.to_string()));
            }
            if !r.body.is_empty() {
                return Err(e("empty body on 304", "body present"));
            }
            // RFC 9110 section 15.4.5: a 304 carries the ETag of the 200.
            hdr(&r, "etag", &etag)?;
            need_tokens(&r, "cache-control", &["no-store"])?;
            obj_cors(&r)?;
            let r = c.get_with(&p, &[("If-None-Match", "\"other\"")]).await?;
            if r.status != hyper::StatusCode::OK {
                return Err(e("200 for non-matching tag", &r.status.to_string()));
            }
            Ok(())
        }
        .await
    );
    need!(
        "conditional: If-Match",
        "8, 9",
        async {
            let p = opath(cid);
            let etag = format!("\"{}\"", cid.to_text());
            let r = c.get_with(&p, &[("If-Match", &etag)]).await?;
            if r.status != hyper::StatusCode::OK {
                return Err(e("200", &r.status.to_string()));
            }
            if r.body != bytes {
                return Err(e("object bytes", "different bytes"));
            }
            let r = c.get_with(&p, &[("If-Match", "\"other\"")]).await?;
            problem(&r, 412, "precondition_failed", true, false)
        }
        .await
    );

    // Not found.
    rpt(
        &mut out,
        "not found: never uploaded",
        "8.4",
        async {
            let id = ContentId::of(b"never-uploaded-conformance-check");
            let p = opath(id);
            problem(&c.get(&p).await?, 404, "not_found", true, false)?;
            problem(&c.head(&p).await?, 404, "not_found", true, true)
        }
        .await,
    );
    rpt(
        &mut out,
        "malformed content id in path",
        "8.1, 9",
        async {
            problem(
                &c.get("/v1/objects/not-a-valid-id").await?,
                400,
                "malformed",
                true,
                false,
            )?;
            let bad = "02aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
            problem(
                &c.get(&format!("/v1/objects/{bad}")).await?,
                400,
                "unsupported_algorithm",
                true,
                false,
            )?;
            problem(
                &c.head("/v1/objects/not-a-valid-id").await?,
                400,
                "malformed",
                true,
                true,
            )
        }
        .await,
    );

    // Leases.
    need!(
        "lease batch for uploaded object",
        "6, 6.3",
        check_lease(c, keys, cid, now, true).await
    );
    rpt(
        &mut out,
        "lease batch for absent object",
        "6, 6.3",
        check_lease(
            c,
            keys,
            ContentId::of(b"never-uploaded-lease-conformance"),
            now,
            false,
        )
        .await,
    );

    // CORS.
    rpt(
        &mut out,
        "CORS preflight on upload",
        "3.4",
        async {
            let r = c
                .options(
                    "/v1/uploads",
                    &[
                        ("Access-Control-Request-Method", "POST"),
                        (
                            "Access-Control-Request-Headers",
                            "Whitespace-Grant, Content-Type",
                        ),
                        ("Origin", "https://example.com"),
                    ],
                )
                .await?;
            if r.status != hyper::StatusCode::NO_CONTENT {
                return Err(e("204", &r.status.to_string()));
            }
            hdr(&r, "access-control-allow-origin", "*")?;
            need_methods(&r, &["POST"])?;
            need_tokens(
                &r,
                "access-control-allow-headers",
                &["Whitespace-Grant", "Content-Type"],
            )
        }
        .await,
    );
    rpt(
        &mut out,
        "CORS preflight on object",
        "3.4",
        async {
            let id = ContentId::of(b"cors-preflight-check");
            let r = c
                .options(
                    &opath(id),
                    &[
                        ("Access-Control-Request-Method", "GET"),
                        ("Access-Control-Request-Headers", "Range"),
                        ("Origin", "https://example.com"),
                    ],
                )
                .await?;
            if r.status != hyper::StatusCode::NO_CONTENT {
                return Err(e("204", &r.status.to_string()));
            }
            hdr(&r, "access-control-allow-origin", "*")?;
            need_methods(&r, &["GET", "HEAD"])?;
            need_tokens(&r, "access-control-allow-headers", &["Range"])
        }
        .await,
    );
    rpt(
        &mut out,
        "CORS headers on answers",
        "3.4",
        async {
            hdr(
                &c.get("/provider").await?,
                "access-control-allow-origin",
                "*",
            )?;
            let u = c
                .post(
                    "/v1/uploads",
                    vec![],
                    &[("Content-Type", "application/octet-stream")],
                )
                .await?;
            upload_cors(&u)?;
            obj_cors(&c.get(&opath(ContentId::of(b"cors-answer-check"))).await?)
        }
        .await,
    );

    rpt(
        &mut out,
        "unknown path",
        "9",
        async {
            problem(
                &c.get("/v1/nonexistent").await?,
                404,
                "not_found",
                false,
                false,
            )
        }
        .await,
    );
    rpt(
        &mut out,
        "unknown protocol version",
        "3.3, 9",
        async {
            problem(
                &c.get("/v99/objects/something").await?,
                404,
                "unknown_protocol_version",
                false,
                false,
            )
        }
        .await,
    );

    out
}

async fn check_desc(c: &Client, keys: &SuiteKeys<'_>) -> Result<(), String> {
    let r = c.get("/provider").await?;
    if r.status != hyper::StatusCode::OK {
        return Err(e("200", &r.status.to_string()));
    }
    media_type(&r, "application/vnd.whitespace.provider-description")?;
    let d = ProviderDescription::from_bytes(&r.body).map_err(|x| format!("{x}"))?;
    if d.provider() != keys.provider_id {
        return Err(e("provider id matches", "mismatch"));
    }
    let v = d.versions();
    if !v.contains(&1) {
        return Err(e("versions include 1", &format!("{v:?}")));
    }
    // The parser above refuses versions out of order and limits outside the protocol's.
    Ok(())
}

async fn check_up(
    c: &Client,
    keys: &SuiteKeys<'_>,
    bytes: &[u8],
    now: UnixTime,
) -> Result<(), String> {
    let g = grant(keys.grant_key, keys.provider_id, bytes, now, 900)?;
    let r = upload(c, &g, bytes).await?;
    if r.status != hyper::StatusCode::NO_CONTENT {
        return Err(e("204", &r.status.to_string()));
    }
    upload_cors(&r)
}

async fn upload_refusals(
    c: &Client,
    keys: &SuiteKeys<'_>,
    bytes: &[u8],
    now: UnixTime,
) -> Result<Vec<(&'static str, &'static str, Result<(), String>)>, String> {
    let mut out = Vec::new();
    let other = SigningKey::generate(SignatureAlgorithm::MlDsa65).map_err(|x| format!("{x}"))?;
    let cases = vec![
        (
            "upload refused: wrong signer",
            "5.3, 9",
            grant(&other, keys.provider_id, bytes, now, 900)?,
            bytes,
            403,
            "wrong_signer",
        ),
        (
            "upload refused: expired grant",
            "5.3, 9",
            grant(
                keys.grant_key,
                keys.provider_id,
                bytes,
                UnixTime::from_secs(now.as_secs().saturating_sub(2000)),
                900,
            )?,
            bytes,
            403,
            "expired",
        ),
        (
            "upload refused: body longer than grant size",
            "5.4, 9",
            grant(keys.grant_key, keys.provider_id, &[0u8; 100], now, 900)?,
            &[0u8; 200],
            422,
            "size_mismatch",
        ),
        (
            "upload refused: body shorter than grant size",
            "5.4, 9",
            grant(keys.grant_key, keys.provider_id, &[0u8; 200], now, 900)?,
            &[0u8; 100],
            422,
            "size_mismatch",
        ),
        (
            "upload refused: hash mismatch",
            "5.4, 9",
            grant(keys.grant_key, keys.provider_id, &[42u8; 100], now, 900)?,
            &[99u8; 100],
            422,
            "hash_mismatch",
        ),
        (
            "upload refused: wrong provider",
            "5.3, 9",
            grant(keys.grant_key, other_prov(keys), &[77u8; 100], now, 900)?,
            &[77u8; 100],
            403,
            "wrong_provider",
        ),
    ];
    for (name, section, g, body, status, code) in cases {
        let r = match upload(c, &g, body).await {
            Ok(r) => problem(&r, status, code, false, false),
            Err(x) => Err(x),
        };
        out.push((name, section, r));
    }
    Ok(out)
}

async fn check_lease(
    c: &Client,
    keys: &SuiteKeys<'_>,
    obj: ContentId,
    now: UnixTime,
    present: bool,
) -> Result<(), String> {
    let l = lease(keys, &[obj], now)?;
    let batch = LeaseBatch::new(vec![l]).map_err(|x| format!("{x}"))?;
    let body = batch.to_bytes().map_err(|x| format!("{x}"))?;
    let r = c
        .post(
            "/v1/leases",
            body,
            &[("Content-Type", "application/vnd.whitespace.lease-batch")],
        )
        .await?;
    if r.status != hyper::StatusCode::OK {
        return Err(e("200", &r.status.to_string()));
    }
    media_type(&r, "application/vnd.whitespace.lease-batch-answer")?;
    let ans = LeaseBatchAnswer::from_bytes(&r.body).map_err(|x| format!("{x}"))?;
    ans.check_answers(&batch).map_err(|x| format!("{x}"))?;
    let results = ans.results();
    if results.len() != 1 {
        return Err(e("1 result", &format!("{} results", results.len())));
    }
    match results.first().ok_or("empty")? {
        LeaseResult::Acknowledged(ack) => {
            let st = ack.states();
            if st.len() != 1 {
                return Err(e("1 state", &format!("{} states", st.len())));
            }
            let exp = if present {
                ObjectState::Present
            } else {
                ObjectState::Absent
            };
            let got = st.first().ok_or("empty")?;
            if *got != exp {
                Err(e(&format!("{exp:?}"), &format!("{got:?}")))
            } else {
                Ok(())
            }
        }
        LeaseResult::Refused(code) => Err(e(
            if present { "Present" } else { "Absent" },
            &format!("refused: {}", code.as_str()),
        )),
    }
}
