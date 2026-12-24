//! The paid parts of signed terms, as the payments module asks for them:
//! sections 4 and 6 of `docs/decisions/0011-collaborations.md`.

use std::sync::Arc;

use sqlx::PgConnection;
use ws_protocol::AccountId;

use crate::{BasisPoints, LookupFuture};

/// In the [`AppState`](crate::AppState) of a hub on which organisations pay
/// for work ([`with_extension`](crate::AppState::with_extension)). No hub
/// installs it before the questions in section 12 of
/// `docs/decisions/0011-collaborations.md` are answered. Without it, nobody can
/// pay for a part.
#[derive(Debug, Clone, Copy)]
pub struct PaidWorkOpen;

/// A part as whoever pays for it read it: by its place in one version of the
/// terms, so nobody pays another price than the one on their screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartName {
    /// The request that the terms belong to.
    pub request: [u8; 16],
    /// The number of the version.
    pub version: i32,
    /// The place of the part in it, from 0.
    pub index: u16,
}

/// What the signed terms say about a part that can be paid now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartToPay {
    /// Names the part within its request, the same in each version of the
    /// terms that keeps it.
    pub key: [u8; 32],
    /// The price in euro cents.
    pub price: u32,
    /// The commission that both sides signed with the price.
    pub commission: BasisPoints,
}

/// The terms that two sides signed, for the payments module.
///
/// The collaborations module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction.
pub trait AgreedParts: Send + Sync + 'static {
    /// Who delivers the part, or `None` if there is no such part. Locks
    /// nothing. The caller locks that account and then asks
    /// [`to_pay`](Self::to_pay).
    fn delivered_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        part: &'a PartName,
    ) -> LookupFuture<'a, Option<AccountId>>;

    /// What `payer` has to pay for the part, or `None` if they do not have to
    /// or not yet: another side pays, the version does not hold, or it is too
    /// early. Locks the request until the caller's transaction ends. Call it
    /// after the locks of both accounts and before those of the caller's own
    /// schema.
    fn to_pay<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        part: &'a PartName,
    ) -> LookupFuture<'a, Option<PartToPay>>;

    /// What `payer` has to pay now for the part of `request` that `key` names,
    /// and who delivers it, whatever version holds. The payments module asks it
    /// when a charge arrives, since the terms can be others than when the page
    /// opened. Otherwise as [`to_pay`](Self::to_pay), but the caller holds no
    /// lock of an account.
    fn still_to_pay<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        request: &'a [u8; 16],
        key: &'a [u8; 32],
    ) -> LookupFuture<'a, Option<(AccountId, PartToPay)>>;
}

/// In the [`AppState`](crate::AppState) of a hub and of its worker, which both
/// hear of charges: what knows the signed terms.
#[derive(Clone)]
pub struct Agreements(pub Arc<dyn AgreedParts>);
