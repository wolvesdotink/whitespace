//! An accepted request on a hub that is open for paid work, whose organisation
//! pays, with a stand-in for the payments module.

use std::sync::atomic::{AtomicU16, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_collaborations::{DraftRecords, SignedParts};
use ws_core::{
    AgreedParts, BasisPoints, CollaborationDrafts, CommissionRate, ForPartnership, LookupFuture,
    MonthMoney, MonthsMoney, NextMonth, PaidMonths, PaidPart, PaidWorkOpen, PartMoney, PartName,
    PartStage, PartToPay, PartsMoney, ProjectsOpen, parse_hex,
};

use ws_protocol::terms::PartKind;
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::table::{ORGANISATION, START, TODAY, Table, TestKeys, version};
use super::{Reply, account};

/// Until when somebody can object to a part, or staff decide about one.
pub const UNTIL: i64 = 1_800_604_800;

/// The hub's rate, which a test changes.
pub struct Rate(pub Arc<AtomicU16>);

impl CommissionRate for Rate {
    fn rate<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints> {
        Box::pin(async { Ok(BasisPoints::new(self.0.load(SeqCst)).unwrap()) })
    }
}

/// A stand-in for the payments module: the parts that are paid, and what became
/// of the money.
#[derive(Clone, Default)]
pub struct Money {
    pub paid: Arc<Mutex<Vec<PaidPart>>>,
    pub moved: Arc<Mutex<Vec<Moved>>>,
    pub months: Arc<Mutex<PaidMonths>>,
}

pub type Moved = ([u8; 32], PartStage);

impl Money {
    /// The organisation paid for the part `key`, whose money is at `stage`.
    pub fn at(&self, key: [u8; 32], stage: PartStage) {
        self.put(key, stage, None, 0);
    }

    /// The same, and the bank asks since `asks_since`, or asked for `asked_days`.
    pub fn put(&self, key: [u8; 32], stage: PartStage, asks_since: Option<u64>, asked_days: u32) {
        let mut paid = self.paid.lock().unwrap();
        paid.retain(|part| part.key != key);
        paid.push(PaidPart {
            key,
            payer: Some(account(ORGANISATION)),
            stage,
            until: matches!(stage, PartStage::Live | PartStage::Objected).then_some(UNTIL),
            asks_since: asks_since.map(|since| i64::try_from(since).unwrap()),
            asked_days,
        });
    }
}

impl PartMoney for Money {
    fn paid<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<PaidPart>> {
        Box::pin(async { Ok(self.paid.lock().unwrap().clone()) })
    }

    fn move_to<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        key: &'a [u8; 32],
        to: PartStage,
        _: Option<UnixTime>,
    ) -> LookupFuture<'a, bool> {
        self.moved.lock().unwrap().push((*key, to));
        let is_paid = self
            .paid
            .lock()
            .unwrap()
            .iter()
            .any(|paid| paid.key == *key);
        if is_paid {
            self.at(*key, to);
        }
        Box::pin(async { Ok(true) })
    }
}

impl MonthMoney for Money {
    fn months<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, PaidMonths> {
        Box::pin(async { Ok(self.months.lock().unwrap().clone()) })
    }

    fn end<'a>(&'a self, _: &'a mut PgConnection, _: &'a [u8; 16]) -> LookupFuture<'a, ()> {
        self.months.lock().unwrap().next = Some(NextMonth::Ended(START.cast_signed()));
        Box::pin(async { Ok(()) })
    }
}

/// The account of seed 1 works for [`ORGANISATION`], on a hub that is open for
/// paid work.
pub struct Work {
    pub table: Table,
    pub organisation: String,
    pub rate: Arc<AtomicU16>,
    pub money: Money,
    pub terms: SignedParts<TestKeys>,
}

impl Work {
    pub async fn start(pool: PgPool) -> Self {
        let (rate, money) = (Arc::new(AtomicU16::new(500)), Money::default());
        let open = PaidWorkOpen(Arc::new(Rate(rate.clone())));
        let moves = PartsMoney(Arc::new(money.clone()));
        let months = MonthsMoney(Arc::new(money.clone()));
        let add = |state: ws_core::AppState| {
            let state = state.with_extension(open).with_extension(ProjectsOpen);
            state.with_extension(moves).with_extension(months)
        };
        let mut table = Table::start_with(pool, add).await;
        Self {
            organisation: table.ask_organisation().await,
            terms: SignedParts(table.keys.clone()),
            table,
            rate,
            money,
        }
    }

    /// The organisation writes `body`.
    pub async fn write_for(&self, body: Value) -> Reply {
        let path = format!("/requests/{}/terms{}", self.table.id, self.organisation);
        let written = self.table.site.tell("POST", account(3), &path, body);
        written.await
    }

    /// Both sides sign the version `number`, the organisation last.
    pub async fn sign(&self, number: u32) {
        let first = self.table.sign(1, number).await;
        first.assert_status(StatusCode::OK);
        let second = self.table.sign_for(3, &self.organisation, number).await;
        second.assert_status(StatusCode::OK);
    }

    pub async fn agree(&self, body: Value) {
        let number = u32::try_from(body["number"].as_u64().unwrap()).unwrap();
        let written = self.table.write(1, body).await;
        written.assert_status(StatusCode::CREATED);
        self.sign(number).await;
    }

    /// `who` calls the route `path` of the partnership, for the organisation if
    /// they are its admin.
    pub async fn partnership(&self, method: &str, who: u8, path: &str, body: Value) -> Reply {
        let query = if who == 3 {
            self.organisation.as_str()
        } else {
            ""
        };
        let path = format!("/requests/{}/partnership{path}{query}", self.table.id);
        let site = &self.table.site;
        if body.is_null() {
            return site.ask(method, account(who), &path).await;
        }
        site.tell(method, account(who), &path, body).await
    }

    /// `author` publishes the content `name` for the partnership at `at`.
    /// Answers its id and who paid.
    pub async fn counts(&self, author: u8, name: &[u8], at: u64) -> (String, Option<AccountId>) {
        let months = MonthsMoney(Arc::new(self.money.clone()));
        let state = self.table.state().with_extension(months);
        let (request, content) = (parse_hex(self.table.id.as_bytes()), ContentId::of(name));
        let post = ForPartnership {
            request: &request.unwrap(),
            author: &account(author),
            content: &content,
            kind: PartKind::Story,
            at: UnixTime::from_secs(at),
        };
        let mut conn = self.table.site.pool.acquire().await.unwrap();
        let payer = DraftRecords.counts_for_partnership(&state, &mut conn, post);
        (content.to_text(), payer.await.unwrap())
    }

    pub async fn to_pay(&self, payer: u8, version: i32, index: u16) -> Option<PartToPay> {
        self.asks(payer, version, Some(index)).await
    }

    /// What `payer` has to pay for a part, or for a first month.
    pub async fn asks(&self, payer: u8, version: i32, index: Option<u16>) -> Option<PartToPay> {
        let request = parse_hex(self.table.id.as_bytes()).unwrap();
        let part = PartName {
            request,
            version,
            index,
        };
        let mut conn = self.table.site.pool.acquire().await.unwrap();
        let to_pay = self.terms.to_pay(&mut conn, &account(payer), &part).await;
        to_pay.unwrap()
    }
}

/// The version `number`, whose parts are posts of the first side that show and
/// cost what `parts` says. The other side pays.
pub fn priced(number: u32, parts: &[(&str, Option<u32>)]) -> Value {
    let part = |(shows, price): &(&str, Option<u32>)| {
        json!({ "kind": "post", "by": "first", "last_day": TODAY + 1, "shows": shows,
                "price": price })
    };
    let mut version = version(number);
    version["parts"] = parts.iter().map(part).collect();
    if parts.iter().any(|(_, price)| price.is_some()) {
        version["payer"] = json!("second");
    }
    version
}
