//! The parts with a price: what the payments module asks of the terms, and what
//! a new version may do to a part that somebody paid.

use std::collections::HashMap;

use sqlx::PgConnection;
use ws_core::{
    AgreedParts, AppState, BasisPoints, KeyDirectory, LookupFuture, PaidWorkOpen, PartMoney,
    PartName, PartStage, PartToPay, PartsMoney,
};
use ws_crypto::ContentHash;
use ws_protocol::AccountId;
use ws_protocol::terms::{Payment, Terms};

use crate::drafts::{DAY, PartKey, keys};
use crate::error::{Code, Failure};
use crate::moderation::lookup;
use crate::store::ACCEPTED;
use crate::terms::{held, stored};

/// From how many days before its last day a part can be paid. The money of a
/// part waits at most 90 days: section 8 of the decision.
const PAY_AHEAD: u64 = 45;

impl PartKey {
    /// The [`key`](PartToPay::key) of the part for the payments module.
    pub(crate) fn of_money(self) -> [u8; 32] {
        let named = [&self.words[..], &self.nth.to_be_bytes()].concat();
        *ContentHash::of(&named).as_bytes()
    }
}

/// The commission that the terms after `held` state: the one of the terms that
/// hold while they have a price, since a part is paid by it, and otherwise the
/// rate of now.
pub(crate) async fn commission(
    state: &AppState,
    conn: &mut PgConnection,
    held: Option<&Terms>,
) -> Result<u16, Failure> {
    let PaidWorkOpen(rates) = open(state)?;
    match held.and_then(|held| held.fields().payment) {
        Some(Payment {
            commission_rate, ..
        }) => Ok(commission_rate),
        None => Ok(rates.rate(conn).await?.value()),
    }
}

/// Refuses a price on a hub that is not open for paid work.
pub(crate) fn open(state: &AppState) -> Result<&PaidWorkOpen, Failure> {
    state.extension::<PaidWorkOpen>().ok_or(Failure::refuse(
        Code::PaidWorkClosed,
        "This hub is not open for paid work.",
    ))
}

fn money(state: &AppState) -> Result<&dyn PartMoney, Failure> {
    let missing = Failure::Internal("the app has no money of parts");
    let PartsMoney(money) = state.extension::<PartsMoney>().ok_or(missing)?;
    Ok(&**money)
}

/// The parts of `held` with a price that `new` does not have any more. Refuses
/// another price for a part that somebody paid or submitted a draft of. The
/// caller has locked `request`.
pub(crate) async fn leaving(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    held: &Terms,
    new: &Terms,
) -> Result<Vec<PartKey>, Failure> {
    let prices = |terms: &Terms| -> HashMap<PartKey, Option<u32>> {
        let prices = terms.fields().parts.iter().map(|part| part.price);
        keys(terms).into_iter().zip(prices).collect()
    };
    let new = prices(new);
    let (mut gone, mut changed) = (Vec::new(), Vec::new());
    for (key, price) in prices(held) {
        match new.get(&key) {
            None if price.is_some() => gone.push(key),
            Some(now) if *now != price => changed.push(key),
            _ => {}
        }
    }
    if changed.is_empty() {
        return Ok(gone);
    }
    let paid = match held.fields().payment {
        Some(_) => money(state)?.paid(conn, request).await?,
        None => Vec::new(),
    };
    let drafts: Vec<([u8; 32], i16)> =
        sqlx::query_as("SELECT DISTINCT part, nth FROM collaborations.drafts WHERE request = $1")
            .bind(&request[..])
            .fetch_all(conn)
            .await?;
    let has_begun =
        |key: &PartKey| paid.contains(&key.of_money()) || drafts.contains(&(key.words, key.nth));
    if changed.iter().any(has_begun) {
        return Err(Failure::refuse(
            Code::PriceFixed,
            "A part that is paid or has a draft keeps its price, or goes.",
        ));
    }
    Ok(gone)
}

/// Gives back what was paid for the parts `gone`, which both sides signed away.
/// What is done stays paid.
pub(crate) async fn give_back(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    gone: &[PartKey],
) -> Result<(), Failure> {
    let money = money(state)?;
    for key in gone {
        let key = key.of_money();
        money.move_to(conn, request, &key, PartStage::Back).await?;
    }
    Ok(())
}

/// The module's [`AgreedParts`], for the app state, with the hub clock.
pub struct SignedParts<K>(pub K);

impl<K: KeyDirectory> SignedParts<K> {
    /// The part that `wanted` finds, by the number of the version that holds,
    /// the place of the part in it and its key, with who delivers it, if
    /// `payer` has to pay for it now. Locks `request`.
    async fn payable(
        &self,
        conn: &mut PgConnection,
        payer: &AccountId,
        request: &[u8; 16],
        wanted: impl Fn(u32, usize, &[u8; 32]) -> bool,
    ) -> Result<Option<(AccountId, PartToPay)>, Failure> {
        let open: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM collaborations.requests
             WHERE id = $1 AND state = $2 AND removed_by = '{}' FOR UPDATE",
        )
        .bind(&request[..])
        .bind(ACCEPTED)
        .fetch_optional(&mut *conn)
        .await?;
        if open.is_none() {
            return Ok(None);
        }
        let Some((number, terms)) = held(conn, request).await? else {
            return Ok(None);
        };
        let fields = terms.fields();
        let Some(payment) = fields.payment.filter(|p| terms.account(p.payer) == *payer) else {
            return Ok(None);
        };
        let today = self.0.peek_hub_clock(conn).await?.as_secs() / DAY;
        let days = today..=today.saturating_add(PAY_AHEAD);
        let mut parts = (keys(&terms).into_iter().map(PartKey::of_money))
            .zip(&fields.parts)
            .enumerate();
        let found = parts.find(|(at, (key, _))| wanted(number, *at, key));
        let found = found.filter(|(_, (_, part))| days.contains(&part.last_day.into()));
        let Some((key, part, price)) = found.and_then(|(_, (k, p))| Some((k, p, p.price?))) else {
            return Ok(None);
        };
        let commission = BasisPoints::new(payment.commission_rate)
            .ok_or(Failure::Internal("a commission is above the whole"))?;
        let to_pay = PartToPay {
            key,
            price,
            commission,
        };
        Ok(Some((terms.account(part.by), to_pay)))
    }
}

impl<K: KeyDirectory> AgreedParts for SignedParts<K> {
    fn delivered_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        part: &'a PartName,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let bytes: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT terms FROM collaborations.terms WHERE request = $1 AND number = $2",
            )
            .bind(&part.request[..])
            .bind(i64::from(part.version))
            .fetch_optional(conn)
            .await?;
            let Some(bytes) = bytes else {
                return Ok(None);
            };
            let terms = stored(&bytes).map_err(lookup)?;
            let part = terms.fields().parts.get(usize::from(part.index));
            Ok(part.map(|part| terms.account(part.by)))
        })
    }

    fn to_pay<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        part: &'a PartName,
    ) -> LookupFuture<'a, Option<PartToPay>> {
        Box::pin(async move {
            let named = |number: u32, at: usize, _: &[u8; 32]| {
                i64::from(number) == i64::from(part.version) && at == usize::from(part.index)
            };
            let found = self.payable(conn, payer, &part.request, named).await;
            Ok(found.map_err(lookup)?.map(|(_, part)| part))
        })
    }

    fn still_to_pay<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        request: &'a [u8; 16],
        key: &'a [u8; 32],
    ) -> LookupFuture<'a, Option<(AccountId, PartToPay)>> {
        Box::pin(async move {
            let found = self.payable(conn, payer, request, |_, _, part| part == key);
            found.await.map_err(lookup)
        })
    }
}
