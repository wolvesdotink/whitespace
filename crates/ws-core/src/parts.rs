//! The paid parts of signed terms, as the payments module asks for them:
//! sections 4 and 6 of `docs/decisions/0011-collaborations.md`.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_protocol::{AccountId, UnixTime};

use crate::{BasisPoints, CommissionRate, LookupFuture};

/// In the [`AppState`](crate::AppState) of a hub on which organisations pay
/// for work ([`with_extension`](crate::AppState::with_extension)), and of
/// its worker: `ws-app` installs it in both if the operator sets
/// `WS_OPEN_PAID_WORK=on`. Section 12 of
/// `docs/decisions/0011-collaborations.md` has the questions that need an answer
/// before. Without it, nobody can agree on a price or pay for a part, and a
/// worker without it asks for no month of a partnership. A price needs
/// [`ProjectsOpen`](crate::ProjectsOpen) too, since a paid part takes its
/// project public.
///
/// It holds the rate that the hub writes as the commission into new terms.
#[derive(Clone)]
pub struct PaidWorkOpen(pub Arc<dyn CommissionRate>);

/// A part as whoever pays for it read it: by its place in one version of the
/// terms, so nobody pays another price than the one on their screen. Or the
/// first month of a partnership, whose terms have one fee for all its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartName {
    /// The request that the terms belong to.
    pub request: [u8; 16],
    /// The number of the version.
    pub version: i32,
    /// The place of the part in it, from 0. `None` for a month.
    pub index: Option<u16>,
}

/// What the signed terms say about a part that can be paid now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartToPay {
    /// Names the part within its request, the same in each version of the
    /// terms that keeps it. `None` for a month, which the payments module names.
    pub key: Option<[u8; 32]>,
    /// The price in euro cents, or the fee for the month.
    pub price: u32,
    /// The commission that both sides signed with the price.
    pub commission: BasisPoints,
}

/// What a payment was for, in the words that both sides signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AgreedWork {
    /// The title of the terms.
    pub title: String,
    /// What the part shows. `null` for a month of a partnership, which pays for
    /// all of its parts.
    pub shows: Option<String>,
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

    /// What `payer` has to pay for a month of the partnership `request` that
    /// begins at `begins_at`, and who delivers in it, whatever version holds.
    /// `None` if there is to be no such month. Otherwise as
    /// [`still_to_pay`](Self::still_to_pay).
    fn month<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        request: &'a [u8; 16],
        begins_at: UnixTime,
    ) -> LookupFuture<'a, Option<(AccountId, PartToPay)>>;

    /// What each of `parts` was for, in their order. Each is a request and the
    /// [`key`](PartToPay::key) of a part in it, or `None` for a month. The
    /// newest version that both signed and that has the part counts, also if
    /// they signed it away since. `None` where nothing that both signed is
    /// left. Asks once for all of them and locks nothing.
    fn work<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        parts: &'a [([u8; 16], Option<[u8; 32]>)],
    ) -> LookupFuture<'a, Vec<Option<AgreedWork>>>;
}

/// In the [`AppState`](crate::AppState) of a hub and of its worker, which both
/// hear of charges: what knows the signed terms.
#[derive(Clone)]
pub struct Agreements(pub Arc<dyn AgreedParts>);

/// How far a part of signed terms is, as far as its money is concerned:
/// section 6 of `docs/decisions/0011-collaborations.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartStage {
    /// Nothing is public yet. The money goes back if the recipient's account is
    /// deleted, and 62 days after the charge.
    Waits,
    /// It is public, and the side that pays can object. Seven days later it is
    /// [`Done`], also if nobody says so.
    ///
    /// [`Done`]: PartStage::Done
    Live,
    /// The side that pays objected, and the money waits for the decision of
    /// staff. Without one it goes back 83 days after the charge.
    Objected,
    /// The money goes to the recipient, also if their account was deleted.
    Done,
    /// The money goes back, also if it is paid only after this.
    Back,
}

/// For how many seconds after a part went live whoever paid can object to it. The app
/// repeats it in its sentences.
pub const OBJECT_FOR: i64 = 7 * 24 * 60 * 60;

/// A part that was paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaidPart {
    /// Its [`key`](PartToPay::key), or the one the payments module gave to a
    /// month.
    pub key: [u8; 32],
    /// Who paid, or `None` once their account is deleted.
    pub payer: Option<AccountId>,
    /// Where it is: [`Back`](PartStage::Back) once its money went back or is
    /// about to, whatever took it.
    pub stage: PartStage,
    /// Until when the side that pays can object to a [`Live`](PartStage::Live)
    /// part, or staff can decide about an [`Objected`](PartStage::Objected) one,
    /// in seconds since the Unix epoch.
    pub until: Option<i64>,
    /// Since when the bank of whoever paid asks for the money, of a part that is
    /// neither done nor back, in seconds since the Unix epoch. Until the bank has
    /// decided, the money goes to nobody, except back to whoever paid if the bank
    /// only inquires and has taken nothing yet.
    pub asks_since: Option<i64>,
    /// How many days began while the bank asked before that and the money
    /// [`Waits`](PartStage::Waits). The last day of the part waits meanwhile.
    pub asked_days: u32,
}

/// The money of the parts of signed terms, for the collaborations module.
///
/// The payments module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, which has locked the request.
/// A part goes by its [`key`](PartToPay::key).
pub trait PartMoney: Send + Sync + 'static {
    /// The parts of `request` that were paid. None of them is paid a second
    /// time. Locks nothing.
    fn paid<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<PaidPart>>;

    /// Moves the money of the part to where the part is now, and answers
    /// `false` if it cannot go there. Then nothing changed: [`Live`] needs money
    /// that is there, and [`Waits`] asks only whether it is. [`Objected`] needs it
    /// too, and of a [`Live`] part comes only for seven days. [`Done`] comes after
    /// one of the two, and what is [`Done`] does not go [`Back`]. A repeat answers
    /// the same. A part that nobody paid goes [`Back`] too: nobody can pay it any
    /// more in a page that is open.
    ///
    /// [`Waits`]: PartStage::Waits
    /// [`Live`]: PartStage::Live
    /// [`Objected`]: PartStage::Objected
    /// [`Done`]: PartStage::Done
    /// [`Back`]: PartStage::Back
    ///
    /// `at` is when the hub published a part that goes [`Live`]. Its seven days count
    /// from then, so both modules name the same end. Without it they begin now.
    fn move_to<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        key: &'a [u8; 32],
        to: PartStage,
        at: Option<UnixTime>,
    ) -> LookupFuture<'a, bool>;
}

/// In the [`AppState`](crate::AppState) of a hub and of its worker: what moves
/// the money of a part.
#[derive(Clone)]
pub struct PartsMoney(pub Arc<dyn PartMoney>);
