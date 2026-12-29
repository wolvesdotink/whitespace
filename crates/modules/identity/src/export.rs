//! The identity section of the account export.

use std::sync::Arc;

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{AccountExport, AccountStanding, BlockCheck, ExportError, ExportFuture, ExportSink};
use ws_crypto::VerifyingKey;
use ws_protocol::{AccountId, KeyId};

use crate::email::EmailView;
use crate::email_key::EmailKey;
use crate::error::Failure;
use crate::sharing::SharedKeyKind;
use crate::store::{self, Device, opener_requests, openers, recoveries};
use crate::text;

/// Writes what the hub records about the account's keys: the account with
/// its root key, its suspensions, its root key changes, those it made for an
/// organisation, its backup key, its email address, its openers, the terms the person accepted, each device key with its certificate, its
/// revocation, the one that waits, its receiving key and what was shared with
/// it, and the replay records of its keys. The format is in the crate README.
pub(crate) struct IdentityExport {
    pub(crate) email_key: Option<Arc<EmailKey>>,
}

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused(_) | Failure::RateLimited(_) | Failure::Suspended(_) => {
            ExportError::Internal("a read was refused")
        }
        Failure::HubKeyUnusable(_) => ExportError::Internal("a read found a hub key unusable"),
    }
}

fn device_record(device: &Device) -> serde_json::Value {
    json!({
        "key_id": text::hex(device.key_id.as_bytes()),
        "certificate": text::base64(&device.certificate),
        "recorded_at": device.recorded_at,
        "revocation": device.revocation.as_ref().map(|r| json!({
            "kind": r.kind.as_str(),
            "envelope": r.envelope.as_deref().map(text::base64),
            "change": r.change_number,
            "recorded_at": r.recorded_at,
        })),
        "waiting_revocation": device.waiting.as_ref().map(|(envelope, due_at)| json!({
            "envelope": text::base64(envelope),
            "due_at": due_at,
        })),
    })
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    email_key: Option<&EmailKey>,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let Some(found) = store::exported_account(conn, account)
        .await
        .map_err(export_error)?
    else {
        return Err(ExportError::Internal("the exported account is missing"));
    };
    let root_key = VerifyingKey::from_bytes(&found.root_key)
        .map_err(|_| ExportError::Internal("a stored root key does not parse"))?;
    sink.record(
        "account",
        &json!({
            "account": text::hex(account.as_bytes()),
            "root_key": text::base64(&found.root_key),
            "root_key_id": text::hex(KeyId::of(&root_key).as_bytes()),
            "recorded_at": found.recorded_at,
            "id_issued_at": found.issued_at,
            "signed_in_only": found.signed_in_only,
        }),
    )
    .await?;

    let suspensions = store::suspensions(conn, account)
        .await
        .map_err(export_error)?;
    for (case_id, ends_at) in suspensions {
        let record = json!({"case_id": text::hex(&case_id), "ends_at": ends_at});
        sink.record("suspension", &record).await?;
    }

    let changes = store::root_key_changes(conn, account)
        .await
        .map_err(export_error)?;
    for (number, envelope, recorded_at, changed_by) in changes {
        let mut record = json!({
            "number": number,
            "envelope": text::base64(&envelope),
            "recorded_at": recorded_at,
        });
        if let Some(owner) = changed_by {
            record["changed_by"] = text::hex(&owner).into();
        }
        sink.record("root_key_change", &record).await?;
    }
    let made = store::organisation_changes_by(conn, account).await;
    for (organisation, recorded_at) in made.map_err(export_error)? {
        let organisation = text::hex(&organisation);
        let record = json!({"organisation": organisation, "recorded_at": recorded_at});
        sink.record("organisation_root_key_change", &record).await?;
    }

    if let Some(statement) = store::backup_key(conn, account)
        .await
        .map_err(export_error)?
    {
        let record = json!({"statement": text::base64(&statement)});
        sink.record("backup_key", &record).await?;
    }

    let email = EmailView::read(conn, account, email_key).await;
    let email = email.map_err(export_error)?;
    if email.email.is_some() || email.consent.is_some() {
        sink.record("email", &email).await?;
    }

    let attempt = recoveries::held(conn, account).await;
    if let Some(attempt) = attempt.map_err(export_error)? {
        let record = json!({
            "started_at": attempt.started_at,
            "opens_at": attempt.opens_at(),
            "ends_at": attempt.ends_at(),
        });
        sink.record("way_back", &record).await?;
    }

    if let Some(list) = openers::list(conn, account).await.map_err(export_error)? {
        let record = json!({"list": text::base64(&list)});
        sink.record("openers", &record).await?;
    }
    for note in openers::taken(conn, account).await.map_err(export_error)? {
        let record = json!({
            "opener": text::hex(&note.opener),
            "taken_on": note.taken_on,
            "taken_by": text::hex(&note.taken_by),
            "first_opened_on": note.first_opened_on,
        });
        sink.record("opener", &record).await?;
    }
    let requests = opener_requests::of_account(conn, account, None).await;
    for (device, request) in requests.map_err(export_error)? {
        let record = json!({"device": text::hex(&device), "request": text::base64(&request)});
        sink.record("opener_request", &record).await?;
    }

    if let Some((version, body, minimum_age, accepted_at, request_body, signature)) =
        store::exported_acceptance(conn, account)
            .await
            .map_err(export_error)?
    {
        sink.record(
            "terms",
            &json!({
                "version": text::hex(&version),
                "text": body,
                "minimum_age": minimum_age,
                "accepted_at": accepted_at,
                "request": {
                    "body": text::base64(&request_body),
                    "signature": String::from_utf8_lossy(&signature),
                },
            }),
        )
        .await?;
    }

    let mut after: Option<KeyId> = None;
    loop {
        let page = store::device_page(conn, account, after.as_ref())
            .await
            .map_err(export_error)?;
        for device in &page {
            sink.record("device", &device_record(device)).await?;
            if let Some(envelope) = &device.receiving_key {
                let (id, envelope) = (device.key_id.as_bytes(), text::base64(envelope));
                let record = json!({"key_id": text::hex(id), "envelope": envelope});
                sink.record("receiving_key", &record).await?;
            }
        }
        let ids: Vec<Vec<u8>> = page.iter().map(|d| d.key_id.as_bytes().to_vec()).collect();
        let shares = store::sharing::shares_of(conn, &ids).await;
        for (device, organisation, kind) in shares.map_err(export_error)? {
            let record = json!({
                "key_id": text::hex(&device),
                "organisation": text::hex(&organisation),
                "kind": SharedKeyKind::numbered(kind),
            });
            sink.record("key_share", &record).await?;
        }
        match page.last() {
            Some(last) if page.len() == usize::try_from(store::EXPORT_PAGE).unwrap_or(0) => {
                after = Some(last.key_id);
            }
            _ => break,
        }
    }

    let mut after: Option<(KeyId, [u8; 16])> = None;
    loop {
        let page = store::replay_page(conn, account, after.as_ref())
            .await
            .map_err(export_error)?;
        for (key, nonce, expires_at) in &page {
            sink.record(
                "replay_record",
                &json!({
                    "key_id": text::hex(key.as_bytes()),
                    "nonce": text::hex(nonce),
                    "expires_at": expires_at,
                }),
            )
            .await?;
        }
        match page.last() {
            Some(&(key, nonce, _))
                if page.len() == usize::try_from(store::EXPORT_PAGE).unwrap_or(0) =>
            {
                after = Some((key, nonce));
            }
            _ => break,
        }
    }
    Ok(())
}

impl AccountExport for IdentityExport {
    fn section(&self) -> &'static str {
        "identity"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, account, self.email_key.as_deref(), sink))
    }
}
