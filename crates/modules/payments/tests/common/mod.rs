//! A hub's database with a payment provider, and paid payments in it.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::sync::Arc;

use sqlx::PgPool;
use uuid::Uuid;
use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountStatus, BalanceTransactionKind, BasisPoints, ChargeId, CheckoutId, ConnectedAccountId,
    CreateCheckout, Currency, FixedRate, ModuleRegistry, Money, PaymentProvider, Transfer,
};
use ws_payments::{PaymentService, Payments, Recipient, open_payment};
use ws_protocol::{AccountId, UnixTime};

pub const START: u64 = 1_800_000_000;
pub const PAYEE: AccountId = AccountId::from_bytes([1; 16]);

pub const fn eur(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}

pub struct Site {
    pub pool: PgPool,
    pub provider: Arc<InMemoryProvider>,
    pub service: PaymentService,
    /// The connected account of [`PAYEE`].
    pub connected: ConnectedAccountId,
}

/// A payment of 10.00 euros with its checkout.
pub struct Paid {
    pub id: Uuid,
    pub checkout: CheckoutId,
    pub charge: ChargeId,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let mut modules = ModuleRegistry::new();
        modules.register(Payments::new()).unwrap();
        modules.migrate(&pool).await.unwrap();
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        provider.set_time(i64::try_from(START).unwrap());
        provider.move_balance(BalanceTransactionKind::TopUp, 100_000, Currency::Eur);
        let connected = provider
            .create_connected_account("DE", "", "a")
            .await
            .unwrap();
        let enabled = AccountStatus::Enabled;
        provider.set_account_status(&connected, enabled).unwrap();
        let service = PaymentService {
            provider: provider.clone(),
            rates: Arc::new(FixedRate::new(BasisPoints::new(1000).unwrap())),
            onboarding_page: String::new(),
            support_page: String::new(),
            giver_cap: 0,
            recipient_cap: 0,
        };
        Self {
            pool,
            provider,
            service,
            connected,
        }
    }

    /// Moves the provider's clock to `after` seconds after the start.
    pub fn at(&self, after: u64) -> UnixTime {
        let now = START + after;
        self.provider.set_time(i64::try_from(now).unwrap());
        UnixTime::from_secs(now)
    }

    /// A payment to [`PAYEE`] that the supporter paid. The hub has heard of
    /// nothing and the fee is not settled.
    pub async fn pay(&self) -> Paid {
        self.pay_to(Recipient::Account(PAYEE), eur(1000)).await
    }

    /// A payment of `amount`, as [`Self::pay`] makes one.
    pub async fn pay_to(&self, recipient: Recipient, amount: Money) -> Paid {
        let id = Uuid::now_v7();
        let mut conn = self.pool.acquire().await.unwrap();
        let now = UnixTime::from_secs(START);
        let opened = open_payment(&mut conn, id, recipient, amount, now);
        assert!(opened.await.unwrap());
        let now = i64::try_from(START).unwrap();
        self.provider.set_time(now);
        let checkout = self.checkout(&id.to_string(), amount).await;
        let charge = self.provider.complete_checkout(&checkout).unwrap();
        Paid {
            id,
            checkout,
            charge,
        }
    }

    /// An open checkout.
    pub async fn checkout(&self, transfer_group: &str, amount: Money) -> CheckoutId {
        let checkout = CreateCheckout {
            amount,
            transfer_group: transfer_group.to_owned(),
            expires_at: i64::try_from(START).unwrap() + 3600,
            success_url: String::new(),
            cancel_url: String::new(),
        };
        let checkout = self.provider.create_checkout(&checkout).await;
        checkout.unwrap().id
    }

    pub async fn transfers(&self, payment: Uuid) -> Vec<Transfer> {
        let group = payment.to_string();
        self.provider.list_transfers(&group).await.unwrap()
    }

    /// The states of a payment's intents, in the order they were made.
    pub async fn intents(&self, payment: Uuid) -> Vec<String> {
        let query = "SELECT state FROM payments.transfer_intents WHERE payment_id = $1 ORDER BY id";
        let states = sqlx::query_scalar(query).bind(payment);
        states.fetch_all(&self.pool).await.unwrap()
    }

    /// The kinds of a payment's entries, sorted.
    pub async fn kinds(&self, payment: Uuid) -> Vec<String> {
        let query = "SELECT kind FROM payments.entries WHERE payment_id = $1 ORDER BY kind";
        let kinds = sqlx::query_scalar(query).bind(payment);
        kinds.fetch_all(&self.pool).await.unwrap()
    }
}
