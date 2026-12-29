//! What moves money between balances, and how the hub reads it afterwards.

use std::collections::BTreeSet;

use aws_lc_rs::hmac;
use tokio::time::Instant;
use ws_core::{
    BalanceOwner, BalanceTransactionKind, ChargeId, ConnectedAccountId, CreateTransfer, Currency,
    Money, Payout, ProviderError, Transfer, WebhookEvent,
};
use ws_fetch::Method;

use crate::{Error, Page, Run, WEBHOOK_SECRET, euros, now, text, until};

impl Run {
    pub(crate) async fn transfers(
        &self,
        to: &ConnectedAccountId,
        page: &mut Page,
    ) -> Result<(), Error> {
        let owner = BalanceOwner::Connected(to.clone());
        let before = self.available(&BalanceOwner::Platform).await?;
        let late = self.charge("pm_card_visa", 20).await?;
        let after = self.available(&BalanceOwner::Platform).await?;
        let what = format!("{before} cents were available before, {after} after");
        page.put("pending", before == after, what);

        let held = self.available(&owner).await?;
        self.transfer("late", &late, to, 10).await?;
        let holds = self.available(&owner).await?;
        let what = format!("the account can pay out {holds} cents, and {held} before");
        page.put("waits", held == holds, what);

        // The money of this card is available at once.
        let charge = self.charge("pm_card_bypassPending", 50).await?;
        let is_settled = self.stripe.read_charge(&charge).await?.settled.is_some();
        let first = self.transfer("first", &charge, to, 30).await?;
        page.put("settled", is_settled, "Stripe took it");

        let key = self.name("take back");
        self.stripe
            .reverse_transfer(&first.id, euros(30), &key)
            .await?;
        let payout = self.payout(&owner, euros(30), "beside").await;
        page.put("beside", is_refused(&payout), said(&payout));

        let second = self.transfer("second", &charge, to, 30).await;
        page.put("again", second.is_ok(), said(&second));
        let second = second?;

        let mut paid_out = 0;
        for least in [1, 50, 100] {
            let payout = self
                .payout(&owner, cents(least), &format!("least {least}"))
                .await;
            if payout.is_ok() {
                page.put("least", true, format!("{least} cents"));
                paid_out = least;
                break;
            }
            page.put("least", false, format!("{least} cents: {}", said(&payout)));
        }
        let rest = self.payout(&owner, cents(3_000 - paid_out), "rest").await;
        page.put("named", rest.is_ok(), said(&rest));
        rest?;
        let key = self.name("below");
        let taken = self
            .stripe
            .reverse_transfer(&second.id, euros(30), &key)
            .await;
        let left = self.available(&owner).await?;
        let what = format!("{}. The account holds {left} cents", said(&taken));
        page.put("below", taken.is_ok() && left < 0, what);

        self.stripe
            .create_refund(&late, &self.name("refund"))
            .await?;
        Ok(())
    }

    pub(crate) async fn dispute(
        &self,
        to: &ConnectedAccountId,
        page: &mut Page,
    ) -> Result<(), Error> {
        let charge = self.charge("pm_card_createDispute", 15).await?;
        let found = until(60, async || {
            let disputes = self.stripe.list_disputes(self.began - 1).await?;
            Ok(disputes
                .into_iter()
                .find(|dispute| dispute.charge_id == charge))
        });
        let dispute = found.await?.ok_or("the test card made no dispute")?;
        let sent = self.transfer("disputed", &charge, to, 10).await;
        let what = format!("{}. The dispute is {:?}", said(&sent), dispute.status);
        page.put("disputed", sent.is_ok() || is_refused(&sent), what);
        Ok(())
    }

    /// What the account did in this run, as the hub reads it.
    pub(crate) async fn books(&self, page: &mut Page) -> Result<(), Error> {
        let asked = Instant::now();
        let moved = self.stripe.list_balance_transactions(0).await?;
        let what = format!("{} took {} ms", moved.len(), asked.elapsed().as_millis());
        // A month of a hub is thousands; some dozens say nothing about it.
        page.put("list", moved.len() >= 1_000, what);
        let unknown: BTreeSet<_> = moved
            .iter()
            .filter_map(|moved| match &moved.kind {
                BalanceTransactionKind::Other(kind) => Some(kind.as_str()),
                BalanceTransactionKind::Charge
                | BalanceTransactionKind::Refund
                | BalanceTransactionKind::Transfer
                | BalanceTransactionKind::TransferReversal
                | BalanceTransactionKind::Dispute
                | BalanceTransactionKind::Payout
                | BalanceTransactionKind::Fee
                | BalanceTransactionKind::TopUp
                | BalanceTransactionKind::ConnectedReserve
                | BalanceTransactionKind::NegativeBalance => None,
            })
            .collect();
        let is_shown = unknown.is_empty() && !moved.is_empty();
        page.put("kinds", is_shown, format!("unknown to it: {unknown:?}"));

        let mut read = BTreeSet::new();
        for kind in ["refund.created", "transfer.created", "transfer.reversed"] {
            let path = format!("/v1/events?limit=1&created[gte]={}&type={kind}", self.began);
            // Stripe lists an event some moments after what it tells of.
            let event = until(30, async || {
                let events = self.plain(Method::GET, &path, &[]).await?;
                Ok(events["data"].get(0).cloned())
            });
            let Some(event) = event.await? else {
                continue;
            };
            let body = event.to_string();
            let event = self
                .stripe
                .verify_webhook(body.as_bytes(), &signature(&body))?
                .event;
            if matches!(
                event,
                WebhookEvent::RefundChanged(_) | WebhookEvent::TransferChanged(_)
            ) {
                read.insert(kind);
            }
        }
        page.put("events", read.len() == 3, format!("it read {read:?}"));
        Ok(())
    }

    /// A charge of a test card, whose number no page has to take.
    async fn charge(&self, card: &str, amount: u64) -> Result<ChargeId, Error> {
        let (cents, group) = ((amount * 100).to_string(), self.name("support"));
        let form = [
            ("amount", cents.as_str()),
            ("currency", "eur"),
            ("payment_method", card),
            ("allowed_payment_method_types[0]", "card"),
            ("confirm", "true"),
            ("transfer_group", group.as_str()),
        ];
        let paid = self
            .plain(Method::POST, "/v1/payment_intents", &form)
            .await?;
        Ok(ChargeId::new(text(&paid, "latest_charge")?.to_owned()))
    }

    async fn transfer(
        &self,
        name: &str,
        charge: &ChargeId,
        to: &ConnectedAccountId,
        amount: u64,
    ) -> Result<Transfer, ProviderError> {
        self.stripe
            .create_transfer(&CreateTransfer {
                amount: euros(amount),
                destination: to.clone(),
                source_transaction: charge.clone(),
                transfer_group: self.name("support"),
                idempotency_key: self.name(&format!("transfer {name}")),
                metadata: Vec::new(),
            })
            .await
    }

    async fn payout(
        &self,
        owner: &BalanceOwner,
        amount: Money,
        name: &str,
    ) -> Result<Payout, ProviderError> {
        let key = self.name(&format!("payout {name}"));
        let bank = match owner {
            BalanceOwner::Connected(id) => self.stripe.read_connected_account(id).await?.bank,
            BalanceOwner::Platform => None,
        };
        let bank = bank.as_deref();
        self.stripe.create_payout(owner, bank, &amount, &key).await
    }

    async fn available(&self, owner: &BalanceOwner) -> Result<i64, ProviderError> {
        self.stripe
            .read_available_balance(owner, Currency::Eur)
            .await
    }
}

/// The header that Stripe would send with `body` now.
fn signature(body: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, WEBHOOK_SECRET.as_bytes());
    let now = now();
    let mac = hmac::sign(&key, format!("{now}.{body}").as_bytes());
    let mac: String = mac
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("t={now},v1={mac}")
}

fn is_refused<T>(answer: &Result<T, ProviderError>) -> bool {
    matches!(answer, Err(ProviderError::Refused(_)))
}

fn said<T>(answer: &Result<T, ProviderError>) -> String {
    match answer {
        Ok(_) => "Stripe took it".to_owned(),
        Err(error) => error.to_string(),
    }
}

fn cents(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}
