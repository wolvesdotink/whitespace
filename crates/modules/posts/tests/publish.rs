//! `PUT /posts/{post_id}`: every refusal code, the order of the checks,
//! retries, and a post that verifies from what the read route returns.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_crypto::{ContentHash, SignatureAlgorithm, SigningKey};
use ws_posts::BODY_LIMIT_BYTES;
use ws_protocol::post::{AspectRatio, Block, ImageBlock, LanguageTag, Post, UnsupportedBlock};
use ws_protocol::{AccountId, ContentId, StructureType, UnixTime};

/// A post of `creator` with these blocks, created at [`START`].
fn post_of(creator: &Creator, blocks: Vec<Block>) -> Vec<u8> {
    creator.sign(
        &Post::new(creator.account, UnixTime::from_secs(START), None, blocks)
            .unwrap_or_else(|err| panic!("{err}")),
    )
}

/// The payload of a correct text post of `account`.
fn payload_of(account: AccountId) -> Vec<u8> {
    Post::new(
        account,
        UnixTime::from_secs(START),
        None,
        vec![text_block("Morning light on the lake.")],
    )
    .and_then(|post| post.to_payload_bytes())
    .unwrap_or_else(|err| panic!("{err}"))
}

/// Offset of the first signature byte of an envelope with a payload of
/// `payload_len` bytes.
fn signature_offset(payload_len: usize) -> usize {
    4 + 1 + 1 + 32 + 4 + payload_len
}

#[sqlx::test(migrations = false)]
async fn a_post_is_published_once_and_verifies_from_the_read_route(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Morning light on the lake.");
    let id = post_id(&envelope);

    let reply = site.publish(&quill, &envelope).await;
    let body = reply.assert_status(StatusCode::CREATED);
    assert_eq!(body["post_id"], id);
    assert_eq!(
        reply.header("location"),
        Some(format!("/posts/{id}").as_str())
    );
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let record = reply.record();

    let read = site.read(&id).await;
    assert_eq!(read.header("cache-control"), Some("no-store"));
    let body = read.assert_status(StatusCode::OK);
    assert_eq!(unb64(body["post"].as_str().unwrap_or_default()), envelope);
    assert_eq!(
        unb64(body["publication"].as_str().unwrap_or_default()),
        record
    );
    // The answer carries no key standing.
    assert!(body.get("keys").is_none(), "{body:#}");

    // The post and the record from the read route verify, with directory
    // answers taken from the hub's own records and the configured hub media
    // key, in place of the signed key directory that does not exist yet.
    let configured = TestMediaKey::from_seed(&MEDIA_SEED);
    let published = site
        .verify_read(&read, configured.verifying_key(), START)
        .await;
    assert_eq!(published.post().as_bytes(), envelope.as_slice());
    let publication = published.publication().contents();
    assert_eq!(publication.account(), quill.account);
    assert_eq!(publication.received_at(), UnixTime::from_secs(START));
    assert_eq!(publication.published_at(), UnixTime::from_secs(START));

    // Directory answers that list another hub media key refuse the record.
    let other = TestMediaKey::from_seed(&[0x01; 32]);
    let result = site
        .try_verify_read(&read, other.verifying_key(), START)
        .await;
    assert!(result.is_err(), "a record of an unlisted key verified");

    assert_eq!(site.events("posts.post_published").await, 1);
}

/// The stored publication request of `id`: the signature header value,
/// method, path, raw query, body hash and body.
async fn stored_request(
    site: &Site,
    id: &str,
) -> (Vec<u8>, String, String, String, Vec<u8>, Option<Vec<u8>>) {
    let post_id = ContentId::from_text(id).unwrap_or_else(|err| panic!("{err}"));
    sqlx::query_as(
        "SELECT request_signature, request_method, request_path, request_query,
                request_body_hash, request_body
         FROM posts.posts WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn the_first_publication_request_is_stored_and_a_retry_keeps_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Asked for once.");
    let id = post_id(&envelope);
    let first = format!("{{\"post\":\"{}\"}}", b64(&envelope));
    site.put_raw(quill.account, &id, first.clone().into_bytes())
        .await
        .assert_status(StatusCode::CREATED);
    // A retry with other body bytes that mean the same.
    let retry = format!("{{ \"post\": \"{}\" }}", b64(&envelope));
    site.put_raw(quill.account, &id, retry.into_bytes())
        .await
        .assert_status(StatusCode::OK);

    let (header, method, path, query, hash, body) = stored_request(&site, &id).await;
    assert_eq!(header, signature(quill.account).into_bytes());
    assert_eq!(method, "PUT");
    assert_eq!(path, format!("/posts/{id}"));
    assert_eq!(query, "");
    assert_eq!(body.as_deref(), Some(first.as_bytes()));
    assert_eq!(hash, ContentHash::of(first.as_bytes()).as_bytes().to_vec());

    // A deletion clears the body, which holds the post, and keeps the rest.
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let after = stored_request(&site, &id).await;
    assert_eq!(after.5, None);
    assert_eq!(
        (after.0, after.1, after.2, after.3, after.4),
        (header, method, path, query, hash)
    );
}

#[sqlx::test(migrations = false)]
async fn a_retry_returns_the_first_record_and_changes_no_time(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Once.");
    let first = site.publish(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);

    site.set_clock(START + 120).await;
    let again = site.publish(&quill, &envelope).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.record(), first.record());
    assert!(again.header("location").is_none());
    assert_eq!(site.events("posts.post_published").await, 1);
    assert_eq!(site.rows().await, 1);

    // The read route serves the first record too.
    let read = site.read(&post_id(&envelope)).await;
    assert_eq!(read.record(), first.record());
}

#[sqlx::test(migrations = false)]
async fn a_retry_is_checked_against_the_first_receipt_time(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Before the revocation.");
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    // A revocation after the receipt time leaves the post published, and a
    // retry still gets its record.
    site.set_clock(START + 10).await;
    site.revoke(quill.key_id()).await;
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn every_refusal_of_the_request_itself(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Morning.");
    let id = post_id(&envelope);
    let body = |value: serde_json::Value| value.to_string().into_bytes();

    // No signature.
    let path = format!("/posts/{id}");
    site.send(request(
        "PUT",
        &path,
        None,
        Body::from(body(json!({"post": b64(&envelope)}))),
    ))
    .await
    .assert_status(StatusCode::UNAUTHORIZED);

    // A path that is no post id, in several ways.
    for bad in [
        "abc",
        &id.to_uppercase(),
        &format!("02{}", &id[2..]),
        &id[..64],
    ] {
        site.put_raw(quill.account, bad, body(json!({"post": b64(&envelope)})))
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    // A query.
    let with_query = format!("/posts/{id}?x=1");
    site.send(request(
        "PUT",
        &with_query,
        Some(quill.account),
        Body::from(body(json!({"post": b64(&envelope)}))),
    ))
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // Bodies that are not the one member object.
    for bad in [
        b"not json".to_vec(),
        body(json!({})),
        body(json!({"post": b64(&envelope), "extra": 1})),
        body(json!({"post": 5})),
        body(json!({"post": format!("{}=", b64(&envelope))})),
        body(json!({"post": "a+b/"})),
    ] {
        site.put_raw(quill.account, &id, bad)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    // Bytes that are no envelope, at their own content id.
    let junk = b"no envelope at all".to_vec();
    site.publish_as(quill.account, &junk)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // A body over the limit.
    let huge = vec![b'a'; BODY_LIMIT_BYTES + 1];
    let reply = site.put_raw(quill.account, &id, huge).await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);

    // Another post id than the envelope's.
    let other = post_id(b"another post");
    site.put_raw(quill.account, &other, body(json!({"post": b64(&envelope)})))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "post_id_mismatch");

    assert_eq!(site.rows().await, 0);
    assert_eq!(site.events("posts.post_published").await, 0);
}

/// A signed post payload with three text blocks, the one at `at` written
/// by hand as `bad`, the raw bytes of a block.
fn payload_with_block(account: AccountId, at: usize, bad: &[u8]) -> Vec<u8> {
    let mut payload = Post::new(
        account,
        UnixTime::from_secs(START),
        None,
        vec![text_block("One.")],
    )
    .and_then(|post| post.to_payload_bytes())
    .unwrap_or_else(|err| panic!("{err}"));
    // The payload ends with the block count, the block and an empty
    // extension list. Rebuild the blocks from the count on.
    let one = [&[0u8, 1, 0, 0, 0, 7, 0, 4][..], b"One.", &[0]].concat();
    let count_at = payload.len() - one.len() - 2;
    payload.truncate(count_at);
    let mut blocks = vec![one.clone(), one.clone(), one];
    blocks[at] = bad.to_vec();
    payload.push(3);
    for block in blocks {
        payload.extend(block);
    }
    payload.push(0);
    payload
}

#[sqlx::test(migrations = false)]
async fn a_block_that_does_not_parse_is_named_in_the_refusal(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    // The three blocks parse as they are.
    let one = [&[0u8, 1, 0, 0, 0, 7, 0, 4][..], b"One.", &[0]].concat();
    let good = EnvelopeSpec::post(payload_with_block(quill.account, 1, &one), &quill.key).build();
    site.publish(&quill, &good)
        .await
        .assert_status(StatusCode::CREATED);

    // A text block that declares a text length of zero, a block of type 0,
    // and a text block with a byte after its extension list.
    for bad in [
        vec![0u8, 1, 0, 0, 0, 3, 0, 0, 0],
        vec![0, 0, 0, 0, 0, 0],
        vec![0, 1, 0, 0, 0, 5, 0, 1, b'x', 0, 0],
    ] {
        for at in [0, 1, 2] {
            let payload = payload_with_block(quill.account, at, &bad);
            let bytes = EnvelopeSpec::post(payload, &quill.key).build();
            site.publish(&quill, &bytes).await.assert_refused_block(
                StatusCode::BAD_REQUEST,
                "malformed",
                u64::try_from(at).unwrap_or(u64::MAX),
            );
        }
    }

    // A parse error of the whole post names no block.
    let mut version = payload_with_block(quill.account, 1, &one);
    version[0] = 2;
    let bytes = EnvelopeSpec::post(version, &quill.key).build();
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unknown_version");
    let mut trailing = payload_with_block(quill.account, 1, &one);
    trailing.push(0);
    let bytes = EnvelopeSpec::post(trailing, &quill.key).build();
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    assert_eq!(site.rows().await, 1);
}

#[sqlx::test(migrations = false)]
async fn every_refusal_of_the_envelope_and_its_signer(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let payload = payload_of(quill.account);

    // over_limit: a language tag longer than 35 bytes.
    let mut long_tag = payload.clone();
    long_tag[25] = 36;
    let tag = vec![b'a'; 36];
    long_tag.splice(26..26, tag);
    let bytes = EnvelopeSpec::post(long_tag, &quill.key).build();
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "over_limit");

    // unknown_version of the payload.
    let mut version = payload.clone();
    version[0] = 2;
    let bytes = EnvelopeSpec::post(version, &quill.key).build();
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unknown_version");

    // unknown_critical_extension of the post.
    let mut critical = payload.clone();
    critical.pop();
    critical.extend([1, 0, 2, 0, 0]);
    let bytes = EnvelopeSpec::post(critical, &quill.key).build();
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unknown_critical_extension");

    // unsupported_algorithm: a signature tag that is no ML-DSA tag.
    let mut bytes = EnvelopeSpec::post(payload.clone(), &quill.key).build();
    bytes[signature_offset(payload.len())] = 0x7f;
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unsupported_algorithm");

    // wrong_structure_type: a post payload in a manifest envelope.
    let mut spec = EnvelopeSpec::post(payload.clone(), &quill.key);
    spec.structure_type = StructureType::MediaManifest.code();
    site.publish(&quill, &spec.build())
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "wrong_structure_type");

    // bad_signature: one changed byte.
    let mut bytes = quill.post("Morning.");
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "bad_signature");

    // wrong_signer: a key the hub has no record of.
    let stranger = Creator {
        account: quill.account,
        key: device_key(9),
    };
    site.publish(&quill, &stranger.post("Morning."))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // wrong_signer: a key of another account than the request's.
    let wren = site.creator(account(2), 2).await;
    let wrens_key = Creator {
        account: quill.account,
        key: device_key(2),
    };
    let wrens_post = wrens_key.post("Hello.");
    site.publish_as(quill.account, &wrens_post)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // wrong_account: a post of another account, whoever signed it.
    site.publish_as(quill.account, &wren.post("Hello."))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    let for_wren = quill.sign(
        &Post::new(
            wren.account,
            UnixTime::from_secs(START),
            None,
            vec![text_block("Hello.")],
        )
        .unwrap_or_else(|err| panic!("{err}")),
    );
    site.publish(&quill, &for_wren)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");

    // not_yet_valid: created more than 300 seconds after the hub clock.
    site.publish(&quill, &quill.post_at(&["Soon."], START + 300))
        .await
        .assert_status(StatusCode::CREATED);
    site.publish(&quill, &quill.post_at(&["Too soon."], START + 301))
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");

    // manifest_mismatch: a post that names a manifest the hub never
    // accepted. tests/images.rs has the other refusals of posts with media.
    let manifest = ContentId::of(b"a manifest");
    let image = Block::Image(
        ImageBlock::new(ContentId::of(b"a photo"), AspectRatio::Portrait4x5, "")
            .unwrap_or_else(|err| panic!("{err}")),
    );
    let photo = quill.sign(
        &Post::new(
            quill.account,
            UnixTime::from_secs(START),
            Some(manifest),
            vec![image, text_block("A caption.")],
        )
        .unwrap_or_else(|err| panic!("{err}")),
    );
    site.publish(&quill, &photo)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");

    assert_eq!(site.rows().await, 1);
    assert_eq!(site.events("posts.post_published").await, 1);
}

#[sqlx::test(migrations = false)]
async fn every_refusal_of_the_publish_rule_names_its_block(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let ok = text_block("Fine.");
    let cases: Vec<(Block, &str)> = vec![
        (
            Block::Unsupported(
                UnsupportedBlock::new(9, b"later").unwrap_or_else(|err| panic!("{err}")),
            ),
            "unsupported_block",
        ),
        (text_block("zero\u{200B}width"), "invalid_characters"),
        (text_block("cafe\u{301}"), "not_normalized"),
        (text_block("trailing "), "invalid_format"),
        (
            text_block(&format!("x{}", "\u{301}".repeat(16))),
            "cluster_too_long",
        ),
    ];
    for (bad, code) in cases {
        let bytes = post_of(&quill, vec![ok.clone(), bad]);
        site.publish(&quill, &bytes).await.assert_refused_block(
            StatusCode::UNPROCESSABLE_ENTITY,
            code,
            1,
        );
    }

    // too_long is about all text blocks together and names no block.
    let half = "a".repeat(2500);
    let fits = post_of(&quill, vec![text_block(&half), text_block(&half)]);
    site.publish(&quill, &fits)
        .await
        .assert_status(StatusCode::CREATED);
    let over = post_of(
        &quill,
        vec![text_block(&half), text_block(&format!("{half}a"))],
    );
    site.publish(&quill, &over)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "too_long");

    // A language tag the protocol knows is fine.
    let tagged = quill.sign(
        &Post::new(
            quill.account,
            UnixTime::from_secs(START),
            None,
            vec![text_block("Guten Morgen.")],
        )
        .unwrap_or_else(|err| panic!("{err}"))
        .with_language(Some(
            LanguageTag::parse("de").unwrap_or_else(|err| panic!("{err}")),
        )),
    );
    site.publish(&quill, &tagged)
        .await
        .assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_post_id_is_never_published_again(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Gone soon.");
    let id = post_id(&envelope);
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    for _ in 0..2 {
        site.publish(&quill, &envelope)
            .await
            .assert_refused(StatusCode::CONFLICT, "post_deleted");
    }
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(site.events("posts.post_published").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_revocation_at_or_before_the_receipt_time_refuses_the_post(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    // R equals the receipt time the hub would record.
    site.revoke_at(quill.key_id(), START).await;
    site.publish(&quill, &quill.post("At R."))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // R one second after the clock still lets the post in.
    site.revoke_at(quill.key_id(), START + 1).await;
    site.publish(&quill, &quill.post("Before R."))
        .await
        .assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn the_first_check_that_fails_decides(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;

    // A path that names another post, and an envelope that does not parse:
    // the id comparison comes first.
    let junk = b"junk".to_vec();
    let body = json!({"post": b64(&junk)}).to_string().into_bytes();
    site.put_raw(quill.account, &post_id(b"other"), body)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "post_id_mismatch");

    // An unknown signer of a post from the future: the signer first.
    let stranger = Creator {
        account: quill.account,
        key: device_key(9),
    };
    site.publish(&quill, &stranger.post_at(&["Later."], START + 1000))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");

    // A broken signature over a payload of an unknown version: the
    // signature first.
    let mut version = payload_of(quill.account);
    version[0] = 2;
    let mut bytes = EnvelopeSpec::post(version, &quill.key).build();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    site.publish(&quill, &bytes)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "bad_signature");

    // A post of another account that breaks the publish rule: the account
    // first.
    let for_wren = quill.sign(
        &Post::new(
            wren.account,
            UnixTime::from_secs(START),
            None,
            vec![text_block("trailing ")],
        )
        .unwrap_or_else(|err| panic!("{err}")),
    );
    site.publish(&quill, &for_wren)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");

    // A post from the future that names a manifest the hub never accepted:
    // the time first, as step 10 comes before the media checks of step 11.
    let image = Block::Image(
        ImageBlock::new(ContentId::of(b"a photo"), AspectRatio::Square, "")
            .unwrap_or_else(|err| panic!("{err}")),
    );
    let photo = quill.sign(
        &Post::new(
            quill.account,
            UnixTime::from_secs(START + 1000),
            Some(ContentId::of(b"a manifest")),
            vec![image],
        )
        .unwrap_or_else(|err| panic!("{err}")),
    );
    site.publish(&quill, &photo)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");

    // A key revoked at the receipt time, on a broken signature and on a
    // post that breaks the publish rule: the signer first, although the
    // revocation is checked again inside the counter section.
    let revoked = Creator {
        account: quill.account,
        key: device_key(8),
    };
    site.add_key(revoked.account, revoked.key.verifying_key())
        .await;
    site.revoke_at(revoked.key_id(), START).await;
    let mut broken = revoked.post("Broken.");
    let last = broken.len() - 1;
    broken[last] ^= 1;
    site.publish(&quill, &broken)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    site.publish(&quill, &revoked.post("trailing "))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // A revoked key on a post from the future: the signer first.
    site.publish(&quill, &revoked.post_at(&["Later."], START + 1000))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");

    // A post from the future that breaks the publish rule: the time first.
    site.publish(&quill, &quill.post_at(&["trailing "], START + 1000))
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");

    // Two blocks that break the rule: the first one.
    let two = post_of(
        &quill,
        vec![text_block("trailing "), text_block("cafe\u{301}")],
    );
    site.publish(&quill, &two).await.assert_refused_block(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_format",
        0,
    );

    // A block that breaks the rule in a post that is too long: the block.
    let long = "a".repeat(5000);
    let both = post_of(&quill, vec![text_block(&long), text_block("cafe\u{301}")]);
    site.publish(&quill, &both).await.assert_refused_block(
        StatusCode::UNPROCESSABLE_ENTITY,
        "not_normalized",
        1,
    );

    // A deleted post whose key was revoked since: the signer first.
    let envelope = quill.post("Deleted.");
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill.account, &post_id(&envelope))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.set_clock(START + 5).await;
    site.revoke(quill.key_id()).await;
    // The receipt time of a deleted post stays recorded, so R after it
    // does not refuse the signer; the deletion does.
    site.publish(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "post_deleted");
    site.revoke_at(quill.key_id(), START).await;
    site.publish(&quill, &envelope)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn a_hub_without_a_media_key_refuses_to_sign(pool: PgPool) {
    let site = Site::build(pool, |posts| posts, None).await;
    let quill = site.creator(account(1), 1).await;
    let reply = site
        .publish(&quill, &quill.post("Nobody signs this."))
        .await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(site.rows().await, 0);
}

#[sqlx::test(migrations = false)]
async fn an_ml_dsa_87_device_key_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let account = account(1);
    let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[3; 32]);
    site.add_key(account, key.verifying_key()).await;
    let bytes = EnvelopeSpec::post(payload_of(account), &key).build();
    site.publish_as(account, &bytes)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unsupported_algorithm");
}
