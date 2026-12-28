//! The paid months of a partnership, as the collaborations module asks for
//! them: section 9 of `docs/decisions/0011-collaborations.md`.

use std::sync::Arc;

use sqlx::PgConnection;

use crate::{LookupFuture, PartStage};

/// A month of a partnership that was paid. Its money moves as that of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaidMonth {
    /// Names it within its request, for [`PartMoney`](crate::PartMoney) too.
    pub key: [u8; 32],
    /// When it began, in Unix seconds.
    pub begins_at: i64,
    /// When it ends. `None` until the hub knows, minutes after the payment.
    pub ends_at: Option<i64>,
    /// Until when the payer can object, once the month is over and before it is
    /// [`Done`](PartStage::Done). Then silence confirms it.
    pub confirm_by: Option<i64>,
    /// Where its money is. [`Waits`](PartStage::Waits) while it runs.
    pub stage: PartStage,
    /// Since when the bank of the payer asks for the money, in Unix seconds, while it
    /// does.
    pub asks_since: Option<i64>,
}

/// What follows the newest month that was paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextMonth {
    /// The hub asks for another one when the newest is over.
    Asked,
    /// It asked, and the charge failed. The provider tries it again, for up to
    /// two weeks. Until then nobody paid for the time after the newest month.
    Failed,
    /// None: at this time, in Unix seconds, the hub or a side ended it.
    Ended(i64),
}

/// What an organisation paid for a partnership.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaidMonths {
    /// The newest 24, the newest first.
    pub months: Vec<PaidMonth>,
    /// `None` if no month was paid.
    pub next: Option<NextMonth>,
}

/// The months of a partnership, for the collaborations module.
///
/// The payments module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, which has locked the request.
pub trait MonthMoney: Send + Sync + 'static {
    /// What was paid for the partnership `request`. Locks nothing.
    fn months<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, PaidMonths>;

    /// Asks for no further month and ends the page on which somebody could pay
    /// the first one. What is paid stays paid. A repeat changes nothing.
    fn end<'a>(&'a self, conn: &'a mut PgConnection, request: &'a [u8; 16])
    -> LookupFuture<'a, ()>;
}

/// In the [`AppState`](crate::AppState) of a hub: what knows the paid months.
#[derive(Clone)]
pub struct MonthsMoney(pub Arc<dyn MonthMoney>);
