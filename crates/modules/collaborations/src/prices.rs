//! The parts with a price: what the payments module asks of the terms, what a
//! new version may do to a part that somebody paid, and where its money goes.

use std::collections::HashMap;

use futures_util::TryStreamExt as _;
use sqlx::PgConnection;
use ws_core::{
    AgreedParts, AgreedWork, AppState, BasisPoints, KeyDirectory, LookupFuture, OBJECT_FOR,
    PaidPart, PaidWorkOpen, PartMoney, PartName, PartStage, PartToPay, PartsMoney, ProjectFounding,
    ProjectsOpen, SignedRequest, begin_write,
};
use ws_crypto::ContentHash;
use ws_protocol::terms::{Part, Side, Terms};
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::drafts::{DAY, PartKey, keys, part_of};
use crate::error::{Code, Failure};
use crate::moderation::lookup;
use crate::partnership::{begins_on, ended_by};
use crate::parts::newest_drafts;
use crate::store::{ACCEPTED, id};
use crate::terms::{acting_side, changed, held, stored};

/// From how many days before its last day a part can be paid. The money of a
/// part waits at most 90 days: section 8 of the decision. The app repeats it in
/// `MoneyOfPart.tsx`.
const PAY_AHEAD: u64 = 45;

impl PartKey {
    /// The [`key`](PartToPay::key) of the part for the payments module.
    pub(crate) fn of_money(self) -> [u8; 32] {
        let named = [&self.words[..], &self.nth.to_be_bytes()].concat();
        *ContentHash::of(&named).as_bytes()
    }
}

/// The commission that the terms after `held` state: the one of the terms that
/// hold while they have a price or are a partnership, since a part or a month is
/// paid by it, and otherwise the rate of now.
pub(crate) async fn commission(
    state: &AppState,
    conn: &mut PgConnection,
    held: Option<&Terms>,
) -> Result<u16, Failure> {
    let PaidWorkOpen(rates) = open(state)?;
    let stated = held.and_then(|held| {
        let of_parts = held.fields().payment.map(|p| p.commission_rate);
        of_parts.or(held.fields().monthly.map(|m| m.commission_rate))
    });
    match stated {
        Some(rate) => Ok(rate),
        None => Ok(rates.rate(conn).await?.value()),
    }
}

/// Refuses a price on a hub that is not open for paid work, or for public
/// projects, since a paid part takes its project public.
pub(crate) fn open(state: &AppState) -> Result<&PaidWorkOpen, Failure> {
    let open = state.extension::<PaidWorkOpen>();
    open.filter(|_| state.extension::<ProjectsOpen>().is_some())
        .ok_or(Failure::refuse(
            Code::PaidWorkClosed,
            "This hub is not open for paid work.",
        ))
}

pub(crate) fn projects(state: &AppState) -> Result<&dyn ProjectFounding, Failure> {
    let projects = state.project_founding();
    projects.ok_or(Failure::Internal("the app makes no projects"))
}

pub(crate) fn money(state: &AppState) -> Result<&dyn PartMoney, Failure> {
    let missing = Failure::Internal("the app has no money of parts");
    let PartsMoney(money) = state.extension::<PartsMoney>().ok_or(missing)?;
    Ok(&**money)
}

/// Where the money of the paid parts of `request` is, by their
/// [`of_money`](PartKey::of_money). Nothing for `terms` without a price.
pub(crate) async fn stages(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    terms: &Terms,
) -> Result<HashMap<[u8; 32], PaidPart>, Failure> {
    if terms.fields().payment.is_none() {
        return Ok(HashMap::new());
    }
    paid(state, conn, request).await
}

/// The same whatever the terms say, also for what stands in none.
pub(crate) async fn paid(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<HashMap<[u8; 32], PaidPart>, Failure> {
    let paid = money(state)?.paid(conn, request).await?;
    Ok(paid.into_iter().map(|part| (part.key, part)).collect())
}

/// The last day of `part` as it counts at `now`, in days since the Unix epoch.
/// It waits while the money waits and the bank of whoever paid asks for it: it
/// moves by each day that begins meanwhile.
pub(crate) fn last_day(part: &Part, paid: Option<&PaidPart>, now: UnixTime) -> u64 {
    let waits = paid.filter(|paid| paid.stage == PartStage::Waits);
    let since = waits.and_then(|paid| paid.asks_since);
    let asks = since.map_or(0, |since| {
        (now.as_secs() / DAY).saturating_sub(since.unsigned_abs() / DAY)
    });
    let asked = paid.map_or(0, |paid| paid.asked_days);
    u64::from(part.last_day)
        .saturating_add(asked.into())
        .saturating_add(asks)
}

/// The last day of `part` at `now` if the bank of whoever paid moved it.
pub(crate) fn moved_day(part: &Part, paid: Option<&PaidPart>, now: UnixTime) -> Option<u32> {
    let day = u32::try_from(last_day(part, paid, now)).ok()?;
    (day != part.last_day).then_some(day)
}

/// When each part of `request` went live, by its [`of_money`](PartKey::of_money).
pub(crate) async fn live_parts(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<HashMap<[u8; 32], i64>, Failure> {
    let live: Vec<([u8; 32], i16, i64)> = sqlx::query_as(
        "SELECT part, nth, live_at FROM collaborations.drafts
         WHERE request = $1 AND live_at IS NOT NULL",
    )
    .bind(&request[..])
    .fetch_all(conn)
    .await?;
    let live = live.into_iter();
    Ok(live
        .map(|(words, nth, at)| (PartKey { words, nth }.of_money(), at))
        .collect())
}

/// Until when the side that paid can object to `paid`, which went live at `live`,
/// if it did. The payments module says it, counted from the publication
/// ([`go_live`]). The money of a part that the hub withholds since then waits, and
/// its days begin only once everybody can read it. The side that paid must not read
/// that, so until then they count from the publication too.
pub(crate) fn object_until(paid: &PaidPart, live: Option<i64>) -> Option<i64> {
    match paid.stage {
        PartStage::Waits => live.map(|at| at.saturating_add(OBJECT_FOR)),
        PartStage::Live => paid.until,
        PartStage::Objected | PartStage::Done | PartStage::Back => None,
    }
}

/// When the part with the money `paid` went live, of which the drafts say `live`.
/// Before both modules took one time for it, the payments module could count from
/// a few seconds earlier. Then the part reads that time: the days end when the money
/// goes, and exactly seven of them do not mark a part that the hub withholds.
pub(crate) fn went_live(paid: Option<&PaidPart>, live: i64) -> i64 {
    let counts = paid.filter(|paid| paid.stage == PartStage::Live);
    let until = counts.and_then(|paid| paid.until);
    until.map_or(live, |until| live.min(until.saturating_sub(OBJECT_FOR)))
}

/// Moves the money of the paid part `key` with the part that goes live, and takes
/// the project public, as both sides signed: now, or on the day that its members
/// were told. The hub publishes it at `at`. The money of one `is_withheld` waits until everybody can read it.
/// Answers `false` if the money is not there, and then nothing changed.
pub(crate) async fn go_live(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    key: PartKey,
    at: UnixTime,
    is_withheld: bool,
) -> Result<bool, Failure> {
    let (money, key) = (money(state)?, key.of_money());
    let to = if is_withheld {
        PartStage::Waits
    } else {
        PartStage::Live
    };
    if !money.move_to(conn, request, &key, to, Some(at)).await? {
        return Ok(false);
    }
    let project: Option<[u8; 16]> =
        sqlx::query_scalar("SELECT project FROM collaborations.requests WHERE id = $1")
            .bind(&request[..])
            .fetch_one(&mut *conn)
            .await?;
    if let Some(project) = project {
        projects(state)?.go_public(conn, &project).await?;
    }
    Ok(true)
}

/// The request of a draft, its project, and the key of the part.
type PaidDraftRow = ([u8; 16], Option<[u8; 16]>, [u8; 32], i16);

/// [`ws_core::CollaborationDrafts::draft_project`].
pub(crate) async fn project_of_paid(
    state: &AppState,
    conn: &mut PgConnection,
    draft: &ContentId,
    author: &AccountId,
) -> Result<Option<[u8; 16]>, Failure> {
    let found: Option<PaidDraftRow> = sqlx::query_as(
        "SELECT r.id, r.project, d.part, d.nth
         FROM collaborations.drafts d JOIN collaborations.requests r ON r.id = d.request
         WHERE d.content_id = $1
           AND CASE d.side WHEN 1 THEN r.sender ELSE r.recipient END = $2",
    )
    .bind(&draft.to_bytes()[..])
    .bind(id(author))
    .fetch_optional(&mut *conn)
    .await?;
    let Some((request, project, words, nth)) = found else {
        return Ok(None);
    };
    let Some((_, terms)) = held(conn, &request).await? else {
        return Ok(None);
    };
    let key = PartKey { words, nth };
    if part_of(&terms, &key).is_none_or(|part| part.price.is_none()) {
        return Ok(None);
    }
    let paid = stages(state, conn, &request, &terms).await?;
    let stage = paid.get(&key.of_money()).map(|part| part.stage);
    let is_over = matches!(stage, Some(PartStage::Done | PartStage::Back));
    Ok(project.filter(|_| !is_over))
}

/// [`ws_core::CollaborationDrafts::public_with_part`], also while a decision
/// removes the request: a reversal lets its parts go live again, and nobody
/// would tell those who joined meanwhile.
pub(crate) async fn agreed(
    conn: &mut PgConnection,
    projects: &[[u8; 16]],
) -> Result<Vec<[u8; 16]>, Failure> {
    let ids: Vec<&[u8]> = projects.iter().map(|id| &id[..]).collect();
    let requests: Vec<([u8; 16], [u8; 16])> =
        sqlx::query_as("SELECT id, project FROM collaborations.requests WHERE project = ANY($1)")
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
    let mut agreed = Vec::new();
    for (request, project) in requests {
        let terms = held(conn, &request).await?;
        if terms.is_some_and(|(_, terms)| terms.fields().payment.is_some()) {
            agreed.push(project);
        }
    }
    Ok(agreed)
}

/// The refusal while staff decide about the money of a part.
pub(crate) fn objected() -> Failure {
    Failure::refuse(
        Code::PartObjected,
        "The side that paid for this part objected, and staff decide.",
    )
}

/// The side that pays takes the money of the part `part` of the version
/// `number` back, because nothing came by its last day. A repeat changes
/// nothing.
pub(crate) async fn take_back(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    (number, part): (u32, usize),
) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let ((_, side), _, removed) = acting_side(state, &mut tx, signed, request).await?;
    let held = held(&mut tx, request).await?;
    let (_, terms) = held
        .filter(|(held, _)| *held == number)
        .ok_or_else(changed)?;
    let payer = terms.fields().payment.map(|p| p.payer);
    let paid = terms.fields().parts.get(part);
    let paid = paid.filter(|part| part.price.is_some() && payer == Some(side));
    let key = keys(&terms).get(part).copied();
    let (key, paid) = key.zip(paid).ok_or(Failure::refuse(
        Code::PartNotFound,
        "The terms that hold have no such part for the caller to pay.",
    ))?;
    let stages = stages(state, &mut tx, request, &terms).await?;
    let money = stages.get(&key.of_money());
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let newest = newest_drafts(&mut tx, request, now).await?;
    let (live, holds) = newest.get(&key).copied().unwrap_or_default();
    match money.map(|part| part.stage) {
        Some(PartStage::Objected) => return Err(objected()),
        // The money of one that the hub withholds waits, and only its author reads that.
        Some(PartStage::Waits) if !live => {}
        Some(PartStage::Waits | PartStage::Live | PartStage::Done) => {
            return Err(Failure::refuse(Code::PartLive, "This part is live."));
        }
        Some(PartStage::Back) | None => {}
    }
    // After a removal nobody answers or publishes a draft.
    let holds = holds && !removed;
    if holds || last_day(paid, money, now) >= now.as_secs() / DAY {
        return Err(Failure::refuse(
            Code::PartOpen,
            "The part can still come: its last day is not over, or a draft waits or was approved in the last days.",
        ));
    }
    give_back(state, &mut tx, request, &[key]).await?;
    tx.commit().await?;
    Ok(())
}

/// The parts of `held` with a price that `new` does not have any more. Refuses
/// another price for a part that somebody paid or submitted a draft of, and any
/// price if such a part left the terms before. The caller has locked `request`.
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
    let (old, now) = (prices(held), prices(new));
    let (mut gone, mut changed) = (Vec::new(), Vec::new());
    for (key, price) in &old {
        match now.get(key) {
            None if price.is_some() => gone.push(*key),
            Some(now) if now != price => changed.push(*key),
            _ => {}
        }
    }
    let comes = |(key, price): &(&PartKey, &Option<u32>)| price.is_some() && !old.contains_key(key);
    changed.extend(now.iter().filter(comes).map(|(key, _)| *key));
    if changed.is_empty() {
        return Ok(gone);
    }
    let priced = if held.fields().payment.is_some() {
        held
    } else {
        new
    };
    let paid = stages(state, conn, request, priced).await?;
    let drafts: Vec<([u8; 32], i16)> =
        sqlx::query_as("SELECT DISTINCT part, nth FROM collaborations.drafts WHERE request = $1")
            .bind(&request[..])
            .fetch_all(conn)
            .await?;
    let has_begun = |key: &PartKey| {
        paid.contains_key(&key.of_money()) || drafts.contains(&(key.words, key.nth))
    };
    if changed.iter().any(has_begun) {
        return Err(Failure::refuse(
            Code::PriceFixed,
            "A part that was paid or has a draft keeps its price, or goes for good.",
        ));
    }
    Ok(gone)
}

/// Gives back what was paid for the parts `gone`, which are over. What is done
/// stays paid.
pub(crate) async fn give_back(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    gone: &[PartKey],
) -> Result<(), Failure> {
    let money = money(state)?;
    for key in gone {
        let key = key.of_money();
        money
            .move_to(conn, request, &key, PartStage::Back, None)
            .await?;
    }
    Ok(())
}

/// The module's [`AgreedParts`], for the app state, with the hub clock.
pub struct SignedParts<K>(pub K);

/// The version that holds and its number, if somebody can pay for `request`
/// now. Locks it.
async fn payable(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<Option<(u32, Terms)>, Failure> {
    let open: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM collaborations.requests
         WHERE id = $1 AND state = $2 AND removed_by = '{}' FOR NO KEY UPDATE",
    )
    .bind(&request[..])
    .bind(ACCEPTED)
    .fetch_optional(&mut *conn)
    .await?;
    match open {
        Some(_) => held(conn, request).await,
        None => Ok(None),
    }
}

fn signed_rate(rate: u16) -> Result<BasisPoints, Failure> {
    BasisPoints::new(rate).ok_or(Failure::Internal("a commission is above the whole"))
}

/// What `payer` has to pay for a month of a partnership that begins on `day`,
/// and who delivers in it, by the version that holds, unless a side ended it.
/// Locks `request`.
async fn month(
    conn: &mut PgConnection,
    payer: &AccountId,
    request: &[u8; 16],
    day: u64,
) -> Result<Option<(u32, AccountId, PartToPay)>, Failure> {
    let Some((number, terms)) = payable(conn, request).await? else {
        return Ok(None);
    };
    let monthly = terms.fields().monthly;
    let monthly = monthly.filter(|m| terms.account(m.payer) == *payer);
    let monthly = monthly.filter(|m| begins_on(m, day));
    let Some((monthly, partner)) = monthly.zip(partner(&terms)) else {
        return Ok(None);
    };
    if ended_by(conn, request, number).await?.is_some() {
        return Ok(None);
    }
    let to_pay = PartToPay {
        key: None,
        price: monthly.fee,
        commission: signed_rate(monthly.commission_rate)?,
    };
    Ok(Some((number, partner, to_pay)))
}

/// Who delivers in a partnership: the side that does not pay.
pub(crate) fn partner(terms: &Terms) -> Option<AccountId> {
    let monthly = terms.fields().monthly?;
    let mut sides = [Side::First, Side::Second].into_iter();
    let partner = sides.find(|side| *side != monthly.payer)?;
    Some(terms.account(partner))
}

impl<K: KeyDirectory> SignedParts<K> {
    /// The part that `wanted` finds, by the number of the version that holds,
    /// the place of the part in it and its key, with who delivers it, if
    /// `payer` has to pay for it now. Locks `request`.
    async fn part(
        &self,
        conn: &mut PgConnection,
        payer: &AccountId,
        request: &[u8; 16],
        wanted: impl Fn(u32, usize, &[u8; 32]) -> bool,
    ) -> Result<Option<(AccountId, PartToPay)>, Failure> {
        let Some((number, terms)) = payable(conn, request).await? else {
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
        let to_pay = PartToPay {
            key: Some(key),
            price,
            commission: signed_rate(payment.commission_rate)?,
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
            let Some(index) = part.index else {
                return Ok(partner(&terms));
            };
            let part = terms.fields().parts.get(usize::from(index));
            // What a month owes is no part to pay for.
            let part = part.filter(|_| terms.fields().monthly.is_none());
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
            let is_named = |number: u32| i64::from(number) == i64::from(part.version);
            let Some(index) = part.index else {
                let today = self.0.peek_hub_clock(conn).await?.as_secs() / DAY;
                let month = month(conn, payer, &part.request, today).await;
                let month = month.map_err(lookup)?;
                let month = month.filter(|(number, ..)| is_named(*number));
                return Ok(month.map(|(.., month)| month));
            };
            let named =
                |number: u32, at: usize, _: &[u8; 32]| is_named(number) && at == usize::from(index);
            let found = self.part(conn, payer, &part.request, named).await;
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
            let found = self.part(conn, payer, request, |_, _, part| part == key);
            found.await.map_err(lookup)
        })
    }

    fn month<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        request: &'a [u8; 16],
        begins_at: UnixTime,
    ) -> LookupFuture<'a, Option<(AccountId, PartToPay)>> {
        Box::pin(async move {
            let month = month(conn, payer, request, begins_at.as_secs() / DAY).await;
            let month = month.map_err(lookup)?;
            Ok(month.map(|(_, partner, month)| (partner, month)))
        })
    }

    fn work<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        parts: &'a [([u8; 16], Option<[u8; 32]>)],
    ) -> LookupFuture<'a, Vec<Option<AgreedWork>>> {
        Box::pin(async move {
            let requests: Vec<&[u8]> = parts.iter().map(|(request, _)| &request[..]).collect();
            // One version at a time: all of them can be some hundred megabytes.
            let mut signed = sqlx::query_as::<_, (Vec<u8>, Vec<u8>)>(
                "SELECT request, terms
                 FROM collaborations.terms JOIN collaborations.agreed USING (request, number)
                 WHERE request = ANY($1) ORDER BY number DESC",
            )
            .bind(requests)
            .fetch(conn);
            let mut found = vec![None; parts.len()];
            while found.iter().any(Option::is_none)
                && let Some((request, terms)) = signed.try_next().await?
            {
                let terms = stored(&terms).map_err(lookup)?;
                let fields = terms.fields();
                let work = |shows| AgreedWork {
                    title: fields.title.clone(),
                    shows,
                };
                let keys: Vec<_> = (keys(&terms).into_iter().map(PartKey::of_money)).collect();
                let wanted = parts.iter().zip(&mut found);
                for ((_, key), found) in wanted.filter(|((of, _), _)| of[..] == request[..]) {
                    let Some(key) = key else {
                        found.get_or_insert_with(|| work(None));
                        continue;
                    };
                    let mut named = keys.iter().zip(&fields.parts);
                    if let Some((_, part)) = named.find(|(of, _)| *of == key) {
                        found.get_or_insert_with(|| work(Some(part.shows.clone())));
                    }
                }
            }
            Ok(found)
        })
    }
}
