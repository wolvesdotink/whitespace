//! Whom the node serves: the hub and the accounts that `ws-node --connect`
//! recorded, and the connect code it prints.

use sqlx::PgPool;
use ws_fetch::{AddressError, check_address};
use ws_protocol::{AccountId, ConnectionStatement, KeyId, UnixTime, encode_connect_code};
use ws_storage::{ServedAccounts, ServesFuture};

use crate::{NodeError, identity};

/// Why `--connect` refused an argument. Nothing was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArgumentError {
    /// The hub root key id is not 64 lowercase hex digits.
    #[error("the hub root key id is not 64 lowercase hex digits")]
    HubRootKeyId,
    /// The account id is not 32 lowercase hex digits.
    #[error("the account id is not 32 lowercase hex digits")]
    Account,
    /// The hub's fetcher would refuse the address.
    #[error(
        "the base URL is not https with a public DNS name on port 443, such as \
         https://node.example.org, without a slash at the end ({0})"
    )]
    Address(AddressError),
    /// The base URL breaks a rule of the statement: it is too long.
    #[error("the base URL is longer than 255 bytes")]
    AddressLength,
}

/// Reads the arguments of `--connect` into the statement to sign, issued at
/// `now`.
///
/// # Errors
///
/// The [`ArgumentError`] of the first argument that breaks a rule.
pub fn statement(
    hub_root_key_id: &str,
    account: &str,
    base_url: &str,
    now: UnixTime,
) -> Result<ConnectionStatement, ArgumentError> {
    let hub = parse_hex(hub_root_key_id).ok_or(ArgumentError::HubRootKeyId)?;
    let account = parse_hex(account).ok_or(ArgumentError::Account)?;
    check_address(base_url).map_err(|err| match err {
        AddressError::Length => ArgumentError::AddressLength,
        err => ArgumentError::Address(err),
    })?;
    ConnectionStatement::new(
        KeyId::from_bytes(hub),
        AccountId::from_bytes(account),
        base_url.as_bytes(),
        now,
    )
    // The address check above covers every other rule of the URL.
    .map_err(|_| ArgumentError::AddressLength)
}

/// Records the statement's hub and account in the node's database, signs
/// the statement with the identity key and returns the connect code. A
/// repeat records nothing new. It takes no claim, so it runs beside a node
/// that serves.
///
/// # Errors
///
/// [`NodeError::OtherHub`] if the node is connected to another hub; then
/// nothing was recorded. Otherwise a [`NodeError`] of the database, the
/// identity key or the signature.
pub async fn connect(pool: &PgPool, statement: &ConnectionStatement) -> Result<String, NodeError> {
    identity::migrate(pool).await?;
    let key = identity::identity_key(pool).await?;
    let signed = statement.sign(key.signing_key())?;
    let code = encode_connect_code(&signed, key.signing_key().verifying_key())?;

    let mut tx = pool.begin().await?;
    let hub = statement.hub_root_key_id();
    sqlx::query("INSERT INTO node.connected_hub (root_key_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(hub.as_bytes().as_slice())
        .execute(&mut *tx)
        .await?;
    let connected: Vec<u8> = sqlx::query_scalar("SELECT root_key_id FROM node.connected_hub")
        .fetch_one(&mut *tx)
        .await?;
    if connected != hub.as_bytes() {
        return Err(NodeError::OtherHub(crate::hex(&connected)));
    }
    sqlx::query("INSERT INTO node.served_accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(statement.account().as_bytes().as_slice())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(code)
}

/// Serves every account the provider state names, as migration 2 does for a
/// node from before the table. Adopted state can come after that migration.
pub(crate) async fn serve_stored_accounts(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO node.served_accounts (account)
         SELECT account FROM storage.account_holds
         UNION SELECT account FROM storage.objects WHERE account IS NOT NULL
         UNION SELECT account FROM storage.grant_records WHERE account IS NOT NULL
         ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await
    .map(drop)
}

/// The served accounts in the node's database.
#[derive(Debug)]
pub(crate) struct Connected(pub(crate) PgPool);

impl ServedAccounts for Connected {
    fn serves(&self, account: AccountId) -> ServesFuture<'_> {
        Box::pin(async move {
            let served = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM node.served_accounts WHERE account = $1)",
            )
            .bind(account.as_bytes().as_slice())
            .fetch_one(&self.0)
            .await?;
            Ok(served)
        })
    }
}

/// Reads exactly `N` bytes of lowercase hex.
fn parse_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let (pairs, rest) = text.as_bytes().as_chunks();
    if pairs.len() != N || !rest.is_empty() || text.contains(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    let digit = |byte: u8| u8::try_from(char::from(byte).to_digit(16)?).ok();
    let mut bytes = [0; N];
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(bytes)
}
