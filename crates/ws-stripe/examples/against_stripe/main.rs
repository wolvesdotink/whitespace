//! Shows with a Stripe test account what `docs/decisions/0006-money.md`
//! leaves open for step 17: it does what the hub does, through [`Stripe`],
//! asks a person to fill in Stripe's forms, and prints one page. The README
//! says how to run it.
//!
//! It takes a test key alone, so no money moves.

#![expect(
    clippy::print_stdout,
    reason = "a command that prints its result to the terminal"
)]

mod months;
mod transfers;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::Value;
use time::OffsetDateTime;
use tokio::time::{Instant, sleep};
use ws_core::{
    AccountHolder, AccountStatus, Checkout, CheckoutState, ConnectedAccountId, CreateCheckout,
    Currency, Money,
};
use ws_fetch::{HubClient, Method};
use ws_stripe::{API, API_VERSION, MAX_ANSWER_LEN, Mode, SecretKey, Stripe, WebhookSecret};
use zeroize::Zeroizing;

type Error = Box<dyn std::error::Error + Send + Sync>;

const KEY: &str = "WS_STRIPE_KEY";
/// Signs the events that this program hands to the client itself.
const WEBHOOK_SECRET: &str = "whsec_of_this_program";
/// Where Stripe's pages lead back to. Nothing has to answer there.
const BACK: &str = "https://example.org/";
const COUNTRY: &str = "DE";

/// The open points that a run can show: a name for the code, and the point.
const POINTS: [(&str, &str); 25] = [
    ("form", "Stripe's form makes an account that can receive"),
    (
        "bank",
        "The form lets an account correct its bank, which gets another id",
    ),
    ("login", "The account's own login does so too"),
    (
        "by hand",
        "That login neither starts a payout nor changes when payouts go",
    ),
    ("declined", "A declined card leaves the page open"),
    (
        "confirmed",
        "A payment that the bank has to confirm is paid",
    ),
    ("pending", "The money of a card is pending first"),
    ("settled", "A transfer draws on a charge that settled"),
    (
        "waits",
        "The money of a transfer waits as long as that of its charge",
    ),
    (
        "beside",
        "A payout of money that was just taken back is refused",
    ),
    (
        "again",
        "A transfer taken back frees its charge for another",
    ),
    ("named", "A payout goes to the bank account that it names"),
    ("least", "The least amount of a payout in euros"),
    (
        "below",
        "Taking a transfer back can bring an account below zero",
    ),
    (
        "disputed",
        "Stripe's answer to a transfer while a dispute is open",
    ),
    ("events", "The hub can read the events of its own calls"),
    (
        "kinds",
        "The hub knows every kind of movement of the balance",
    ),
    ("list", "The movements of the balance fit into 30 seconds"),
    (
        "begins",
        "A page can begin a monthly support, whose charge has a group",
    ),
    ("ends", "Reading the paid page gives the support its end"),
    (
        "month",
        "A month the hub asked for is charged in full, with its group",
    ),
    (
        "last day",
        "A support begun on the 31st keeps its day when the hub asks for a month",
    ),
    ("unasked", "A month that nobody asked for is not charged"),
    (
        "cancel",
        "Ending a support stops an invoice that Stripe tries again",
    ),
    ("gives up", "A support ends once Stripe gives up on a month"),
];

/// The open points that no run can show, and what can.
const OUT_OF_REACH: [(&str, &str); 7] = [
    (
        "The login of a former owner can be ended",
        "no call does it. Ask Stripe before support opens to organisations",
    ),
    (
        "Staff can pause the payouts of one account in Stripe's dashboard",
        "Stripe does not hold them back for a test account. Try it on a live one of your own",
    ),
    (
        "A charge with a lost dispute below it takes a transfer of the rest",
        "no test card makes a dispute below its charge. Ask Stripe",
    ),
    (
        "How late a payout that was reported paid can fail",
        "a test bank answers at once. Ask Stripe",
    ),
    (
        "Which fees reach the balance outside a charge",
        "a test account is billed none. The first month of a live one shows it",
    ),
    (
        "The total fee is enough on interchange-plus pricing",
        "it needs an account with that pricing",
    ),
    (
        "A supporter can put another card on a support",
        "the hub has no call for that page yet",
    ),
];

#[tokio::main]
async fn main() -> ExitCode {
    let key = Zeroizing::new(std::env::var(KEY).unwrap_or_default());
    match run(&key).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("against_stripe: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The key, if no money moves with it.
fn test_key(text: &str) -> Result<SecretKey, Error> {
    let key = SecretKey::new(text).map_err(|err| format!("{KEY}: {err}"))?;
    match key.mode() {
        Mode::Test => Ok(key),
        Mode::Live => {
            Err(format!("{KEY} is a live key: this program takes a test key alone").into())
        }
    }
}

async fn run(key: &str) -> Result<(), Error> {
    let stripe = Stripe::new(test_key(key)?, vec![WebhookSecret::new(WEBHOOK_SECRET)?])?;
    let run = Run {
        stripe,
        plain: HubClient::new(API)?,
        bearer: Zeroizing::new(format!("Bearer {key}")),
        began: now(),
    };
    let mut page = Page::default();
    let account = run.account(&mut page).await;
    let account = page.reached("the form", account);
    let done = run.pages(&mut page).await;
    page.reached("the payment pages", done);
    if let Some(account) = account {
        let done = run.transfers(&account, &mut page).await;
        page.reached("the transfers", done);
        let done = run.dispute(&account, &mut page).await;
        page.reached("the dispute", done);
        let done = run.bank(&account, &mut page).await;
        page.reached("the bank", done);
    }
    let done = run.monthly_page(&mut page).await;
    page.reached("the monthly page", done);
    let done = run.months(&mut page).await;
    page.reached("the months", done);
    let done = run.books(&mut page).await;
    page.reached("the balance and the events", done);
    page.print();
    Ok(())
}

/// What the run found, by the names in [`POINTS`].
#[derive(Default)]
struct Page {
    found: BTreeMap<&'static str, (bool, String)>,
    stops: Vec<String>,
}

impl Page {
    fn put(&mut self, point: &'static str, is_shown: bool, what: impl Into<String>) {
        self.found.insert(point, (is_shown, what.into()));
    }

    /// Whether a change of the bank shows by its id.
    fn put_bank(&mut self, point: &'static str, before: &Option<String>, after: &Option<String>) {
        let is_new = after.is_some() && before != after;
        let what = if is_new {
            "it has another id"
        } else {
            "it has the id it had"
        };
        self.put(point, is_new, what);
    }

    /// Keeps why a part stopped, so the parts after it still run.
    fn reached<T>(&mut self, part: &str, done: Result<T, Error>) -> Option<T> {
        done.map_err(|err| self.stops.push(format!("{part} stopped: {err}")))
            .ok()
    }

    fn print(&self) {
        println!("\nAgainst a Stripe test account, version {API_VERSION}\n");
        for (name, point) in POINTS {
            let (mark, what) = match self.found.get(name) {
                Some((true, what)) => ("shown    ", what.as_str()),
                Some((false, what)) => ("NOT SHOWN", what.as_str()),
                None => ("NOT SHOWN", "this run did not get there"),
            };
            println!("{mark}  {point}\n             {what}");
        }
        for (point, what) in OUT_OF_REACH {
            println!("NOT SHOWN  {point}\n             {what}");
        }
        for stop in &self.stops {
            println!("\n{stop}");
        }
    }
}

struct Run {
    stripe: Stripe,
    /// For the calls that no hub makes.
    plain: HubClient,
    bearer: Zeroizing<String>,
    began: i64,
}

impl Run {
    /// A connected account that its owner filled in.
    async fn account(&self, page: &mut Page) -> Result<ConnectedAccountId, Error> {
        let name = self.name("account");
        let made =
            self.stripe
                .create_connected_account(AccountHolder::Person, COUNTRY, &name, &name);
        let id = made.await?;
        self.form(&id, "Fill in the form with Stripe's test data, to its end")
            .await?;
        // Stripe can take some moments to look at what the form got.
        let read = until(60, async || {
            let read = self.stripe.read_connected_account(&id).await?;
            Ok((read.status == AccountStatus::Enabled).then_some(read))
        });
        let Some(read) = read.await? else {
            let read = self.stripe.read_connected_account(&id).await?;
            page.put("form", false, format!("it is {:?}", read.status));
            return Err("the account cannot receive, see the first point".into());
        };
        let is_whole = read.reference == Some(name) && read.bank.is_some();
        let bank = read.bank.map_or("no bank", |_| "a bank");
        page.put("form", is_whole, format!("it is enabled, with {bank}"));
        Ok(id)
    }

    async fn form(&self, id: &ConnectedAccountId, what: &str) -> Result<(), Error> {
        let link = self.stripe.create_account_link(id, BACK, BACK).await?;
        ask(&format!("{what}:\n{link}"))
    }

    async fn bank(&self, id: &ConnectedAccountId, page: &mut Page) -> Result<(), Error> {
        let first = self.stripe.read_connected_account(id).await?.bank;
        self.form(id, "Change the bank account to another test IBAN")
            .await?;
        let second = self.stripe.read_connected_account(id).await?.bank;
        page.put_bank("bank", &first, &second);

        // The hub's wait for a new bank holds only if every payout is its own.
        let path = format!("/v1/accounts/{}", id.as_str());
        let login = format!("{path}/login_links");
        let login = self.plain(Method::POST, &login, &[]).await?;
        let login = text(&login, "url")?;
        ask(&format!(
            "Open the recipient's login. Change the bank account to a third test IBAN:\n{login}"
        ))?;
        let third = self.stripe.read_connected_account(id).await?.bank;
        page.put_bank("login", &second, &third);
        let found = answer(
            "Look there for a button that pays out now, and for a setting of when payouts go. \
             Try each you find.\nIs there one of them? Type yes or no, then press Enter. ",
        )?;
        let account = self.plain(Method::GET, &path, &[]).await?;
        let interval = &account["settings"]["payouts"]["schedule"]["interval"];
        let is_closed = found == "no" && interval == "manual";
        let what = format!("one of them is there: {found}. The schedule is {interval}");
        page.put("by hand", is_closed, what);
        Ok(())
    }

    /// What a supporter does on Stripe's page.
    async fn pages(&self, page: &mut Page) -> Result<(), Error> {
        let (group, session) = self.checkout("page", false).await?;
        ask("Try the card 4000 0000 0000 0002, which is declined. Leave the page open")?;
        let read = self.stripe.read_checkout(&session.id).await?;
        let is_open = matches!(read.state, CheckoutState::Open { .. });
        page.put("declined", is_open, state(&read));
        ask("Now pay with the card 4000 0027 6000 3184, and confirm")?;
        let read = self.stripe.read_checkout(&session.id).await?;
        let CheckoutState::Paid { charge_id, .. } = &read.state else {
            page.put("confirmed", false, state(&read));
            return Ok(());
        };
        let charge = self.stripe.read_charge(charge_id).await?;
        let is_ours = charge.transfer_group == Some(group) && charge.amount == euros(12);
        let what = format!("{}, group {:?}", charge.amount, charge.transfer_group);
        page.put("confirmed", is_ours, what);
        Ok(())
    }

    async fn checkout(&self, name: &str, monthly: bool) -> Result<(String, Checkout), Error> {
        let group = self.name(name);
        let session = CreateCheckout {
            amount: euros(12),
            transfer_group: group.clone(),
            expires_at: now() + 12 * 60 * 60,
            success_url: BACK.to_owned(),
            cancel_url: BACK.to_owned(),
            monthly,
        };
        let session = self.stripe.create_checkout(&session).await?;
        let CheckoutState::Open { url } = &session.state else {
            return Err("a new page is not open".into());
        };
        println!("\nOpen this page:\n{url}");
        Ok((group, session))
    }

    /// A call that no hub makes. The fields need no escape: all of them are
    /// names, ids and numbers of this file or of Stripe.
    async fn plain(
        &self,
        method: Method,
        path: &str,
        form: &[(&str, &str)],
    ) -> Result<Value, Error> {
        let form: Vec<_> = form
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let headers = [
            ("authorization", self.bearer.as_str()),
            ("content-type", "application/x-www-form-urlencoded"),
            ("stripe-version", API_VERSION),
        ];
        let deadline = Instant::now() + Duration::from_secs(30);
        let sent = self.plain.send(
            method,
            path,
            &headers,
            form.join("&").into(),
            MAX_ANSWER_LEN,
            deadline,
        );
        let answer = sent.await?;
        let body: Value = serde_json::from_slice(&answer.body)?;
        if answer.status != 200 {
            // All data here is made up, so the sentence names nobody.
            return Err(format!("{path}: {} {}", answer.status, body["error"]["message"]).into());
        }
        Ok(body)
    }

    /// An id for something of this run alone.
    fn name(&self, of: &str) -> String {
        format!("run-{}-{}", self.began, of.replace(' ', "-"))
    }
}

/// Asks every two seconds, for `secs` seconds at most, until there is an answer.
async fn until<T>(
    secs: u64,
    ask: impl AsyncFn() -> Result<Option<T>, Error>,
) -> Result<Option<T>, Error> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let answer = ask().await?;
        if answer.is_some() || Instant::now() > end {
            return Ok(answer);
        }
        sleep(Duration::from_secs(2)).await;
    }
}

/// Waits for the person at the terminal.
fn ask(what: &str) -> Result<(), Error> {
    answer(&format!("{what}\nThen press Enter. ")).map(drop)
}

/// What the person at the terminal typed.
fn answer(what: &str) -> Result<String, Error> {
    print!("\n{what}");
    std::io::stdout().flush()?;
    let mut typed = String::new();
    std::io::stdin().read_line(&mut typed)?;
    Ok(typed.trim().to_lowercase())
}

fn state(of: &Checkout) -> &'static str {
    match of.state {
        CheckoutState::Open { .. } => "the page is open",
        CheckoutState::Unpaid => "the page is done and not paid",
        CheckoutState::Paid { .. } => "the page is paid",
        CheckoutState::Expired => "the page has expired",
    }
}

fn text<'a>(object: &'a Value, field: &str) -> Result<&'a str, Error> {
    let found = object[field].as_str();
    found.ok_or_else(|| format!("Stripe's answer has no {field}").into())
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

fn euros(amount: u64) -> Money {
    Money::new(amount * 100, Currency::Eur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_live_key_ends_the_program_before_it_asks_anything() {
        for key in ["sk_live_made_up", "rk_live_made_up"] {
            let error = run(key).await.unwrap_err().to_string();
            assert!(error.contains("is a live key"), "{error}");
            assert!(!error.contains("made_up"), "{error}");
        }
    }
}
