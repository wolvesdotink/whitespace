//! The legal notice of an organisation, its website and the check that
//! verifies it.
//!
//! The hub draws a code for one organisation and one website. The owner puts
//! it into the file [`FILE_PATH`] of that website, or into a TXT record of
//! its name under [`RECORD_LABEL`], and the hub looks at both. The code is
//! public there and proves nothing by itself: the hub compares it only with
//! that of the organisation that asks.

use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::Method;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tokio::time::Instant;
use ws_core::{
    AccountStanding, LegalNotice, RateLimited, WebsiteUnproven, begin_write_as, hex, publish_all,
};
use ws_fetch::{
    Answer, CheckedAddress, Egress, FetchError, FetchRequest, Fetcher, Slots, check_address,
    deadline_for_size,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure, unpublished};
use crate::store::{Organisation, ROLE_OWNER, lock_for_member, not_a_member, random_id, read};

/// Where a website holds the code. The path never holds the code, so a site
/// that repeats the path in its answer proves nothing.
pub(crate) const FILE_PATH: &str = "/.well-known/whitespace-verification.txt";

/// The name under that of the website whose TXT record can hold the code. An
/// underscore starts no host name, so no website has this one.
pub(crate) const RECORD_LABEL: &str = "_whitespace-verification";

/// The largest file: far above the 32 digits of a code and a line break,
/// far below a page of a website.
const MAX_FILE: u16 = 1024;

/// How many seconds pass between two checks of one organisation. Above the
/// 21 that a fetch takes at most, so an organisation has one at a time.
const CHECK_EVERY: i64 = 60;

/// The most checks at once in one hub process. Each holds a connection and
/// [`MAX_FILE`] bytes for at most 21 seconds. The rate limit lets an account
/// with ten organisations start ten at once, so four accounts with slow
/// sites can fill them, for that long and once in ten minutes.
const CHECKS: NonZeroU32 = NonZeroU32::MIN.saturating_add(31);

/// The most checks of one website at once in one hub process. Above 1, so that a check does
/// not wait for that of another organisation and tell of it by the delay.
const SITE_CHECKS: NonZeroU32 = NonZeroU32::MIN.saturating_add(3);

/// The slots a check takes: one for the file and one for the record.
const SLOTS_EACH: NonZeroU32 = NonZeroU32::MIN.saturating_add(1);

/// How many requests to websites a [`HubReader`] has under way at most.
pub const WEBSITE_FETCHES: u32 = CHECKS.get() * SLOTS_EACH.get();

/// How many looks in a row, about one a day, find no code before the
/// verification ends.
const LOOKS_UNTIL_THE_END: i16 = 14;

/// The look without the code that has the hub tell the owners again. It
/// told them first at the first one.
const REMINDER: i16 = 11;

/// What [`WebsiteReader::read`] returns.
pub type ReadFuture<'a> = Pin<Box<dyn Future<Output = Result<Answer, FetchError>> + Send + 'a>>;

/// What [`WebsiteReader::has_record`] returns.
pub type RecordFuture<'a> = Pin<Box<dyn Future<Output = Result<bool, FetchError>> + Send + 'a>>;

/// Looks for the code at a website. The hub uses [`ws_fetch::Fetcher`];
/// tests, which contact no website, bring their own.
pub trait WebsiteReader: Send + Sync + 'static {
    /// What `website` answers to a `GET` of the file, asked for over
    /// `egress`, which is the same for each.
    fn read<'a>(&'a self, website: &'a CheckedAddress, egress: &'a Egress) -> ReadFuture<'a>;

    /// Whether the TXT record of `website` holds `code`, asked for as in
    /// [`read`](Self::read).
    fn has_record<'a>(
        &'a self,
        website: &'a CheckedAddress,
        code: &'a str,
        egress: &'a Egress,
    ) -> RecordFuture<'a>;
}

/// The guarded fetcher, made at the first check: the worker and the
/// commands of the hub build the module too and never check.
#[derive(Default)]
pub struct HubReader(OnceLock<Result<Fetcher, FetchError>>);

impl HubReader {
    fn fetcher(&self, egress: &Egress) -> Result<&Fetcher, FetchError> {
        let slots = || {
            Slots::new(
                CHECKS.saturating_mul(SLOTS_EACH),
                SITE_CHECKS.saturating_mul(SLOTS_EACH),
            )
        };
        let fetcher = self.0.get_or_init(|| Fetcher::new(slots(), egress));
        fetcher.as_ref().map_err(Clone::clone)
    }
}

impl WebsiteReader for HubReader {
    fn read<'a>(&'a self, website: &'a CheckedAddress, egress: &'a Egress) -> ReadFuture<'a> {
        Box::pin(async move {
            let total_deadline = deadline_for_size(u64::from(MAX_FILE))
                .and_then(|time| Instant::now().checked_add(time))
                .ok_or(FetchError::InvalidRequest)?;
            self.fetcher(egress)?
                .fetch(&FetchRequest {
                    address: website,
                    method: Method::GET,
                    path: FILE_PATH,
                    headers: &[],
                    body: Bytes::new(),
                    max_body: usize::from(MAX_FILE),
                    total_deadline,
                })
                .await
        })
    }

    fn has_record<'a>(
        &'a self,
        website: &'a CheckedAddress,
        code: &'a str,
        egress: &'a Egress,
    ) -> RecordFuture<'a> {
        Box::pin(async move {
            self.fetcher(egress)?
                .has_txt(website, RECORD_LABEL, code)
                .await
        })
    }
}

/// The address of a website, if it is an https origin the hub can fetch.
fn address(website: &str) -> Option<CheckedAddress> {
    check_address(website)
        .ok()
        .filter(|address| address.path().is_empty())
}

/// The one spelling of an origin, or why it is refused.
pub(crate) fn origin(input: &str) -> Result<String, Failure> {
    let address = address(input).ok_or(Failure::refuse(
        Code::InvalidWebsite,
        "The website is https:// and a public host name in lower case, such as \
         https://example.org, with no path and no slash at the end.",
    ))?;
    Ok(format!("https://{}", address.name()))
}

/// Whether the answer of a website holds `code`, or what its owner has to
/// correct. Every failure on the way to the website gets the same answer,
/// so that nobody learns how a name looks from inside the hub's network.
fn proves(answer: Result<Answer, FetchError>, code: &str) -> Result<(), Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let (status, body) = match answer {
        Ok(answer) => (answer.status, Some(answer.body)),
        Err(FetchError::TooLarge(status)) => (status, None),
        Err(FetchError::Encoded(_)) => {
            return refuse(
                Code::WebsiteFileWrong,
                "The website sent the file compressed. It has to send it as it is.",
            );
        }
        Err(FetchError::NoSlot) => {
            return refuse(
                Code::WebsiteCheckBusy,
                "The hub checks too many websites right now. Try again in a minute.",
            );
        }
        Err(
            own @ (FetchError::InvalidRequest
            | FetchError::NoRoots
            | FetchError::TlsSetup
            | FetchError::HubAddress
            | FetchError::NoProcess
            | FetchError::BodyCut),
        ) => {
            return Err(Failure::Internal(own.code()));
        }
        Err(
            FetchError::NameNotResolved
            | FetchError::AddressNotGlobal
            | FetchError::TooManyAddresses
            | FetchError::ConnectTimeout
            | FetchError::Tls
            | FetchError::HeadTimeout
            | FetchError::IdleTimeout
            | FetchError::Deadline
            | FetchError::Unavailable,
        ) => {
            return refuse(
                Code::WebsiteUnreachable,
                "The hub got no answer from the website. It needs a public address, port 443, \
                 a valid certificate and TLS 1.3, and has to answer within seconds.",
            );
        }
    };
    // Some editors begin a text file with a byte order mark.
    let is_code = |body: &[u8]| {
        let text = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
        text.trim_ascii() == code.as_bytes()
    };
    match (status, body) {
        (200, Some(body)) if is_code(&body) => Ok(()),
        (200, Some(_)) => refuse(
            Code::WebsiteFileWrong,
            "The file holds something else than the code of this organisation and website.",
        ),
        (200, None) => refuse(
            Code::WebsiteFileTooLarge,
            "The file is larger than 1024 bytes. It holds the code and nothing else.",
        ),
        (300..=399, _) => refuse(
            Code::WebsiteRedirects,
            "The website redirects, which the hub does not follow. Name the website that \
             serves the file itself.",
        ),
        _ => refuse(
            Code::WebsiteFileMissing,
            "The website has no file at this path: it did not answer with status 200.",
        ),
    }
}

/// Locks the organisation for an owner. Anyone who is not a member gets the
/// 404 of an organisation that does not exist, and never waits.
pub(crate) async fn lock_for_owner(
    conn: &mut PgConnection,
    org: &[u8; 16],
    caller: &AccountId,
) -> Result<(), Failure> {
    let (_, role) = lock_for_member(conn, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    if role == ROLE_OWNER {
        Ok(())
    } else {
        Err(Failure::refuse(
            Code::Forbidden,
            "Only an owner may do this.",
        ))
    }
}

/// Sets the legal notice. A verified organisation stays verified.
pub(crate) async fn set_legal_notice(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    notice: &LegalNotice,
) -> Result<Organisation, Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    lock_for_owner(&mut tx, org, caller).await?;
    sqlx::query(
        "UPDATE organisations.organisations
         SET legal_entity = $2, legal_address = $3, legal_contact = $4
         WHERE id = $1",
    )
    .bind(&org[..])
    .bind(&notice.entity)
    .bind(&notice.address)
    .bind(&notice.contact)
    .execute(&mut *tx)
    .await?;
    let changed = read(&mut tx, caller, org).await?.ok_or_else(not_a_member)?;
    tx.commit().await?;
    Ok(changed)
}

/// Names the website of an organisation, an [`origin`], and returns its
/// code. The website it has already keeps its code and its verification.
/// Another one gets a new code and ends the verification.
pub(crate) async fn set_website(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    website: &str,
) -> Result<String, Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    lock_for_owner(&mut tx, org, caller).await?;
    let kept: Option<String> = sqlx::query_scalar(
        "SELECT website_code FROM organisations.organisations WHERE id = $1 AND website = $2",
    )
    .bind(&org[..])
    .bind(website)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(code) = kept {
        return Ok(code);
    }
    let code = hex(&random_id()?);
    // The time of the last check stays, so that a change of website does
    // not get around the wait between two checks.
    sqlx::query(
        "UPDATE organisations.organisations SET website = $2, website_code = $3 WHERE id = $1",
    )
    .bind(&org[..])
    .bind(website)
    .bind(&code)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM organisations.verified_websites WHERE organisation = $1")
        .bind(&org[..])
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(code)
}

/// How a check ended that nothing refused.
pub(crate) enum Checked {
    /// The organisation is verified, now or since before.
    Verified(Box<Organisation>),
    /// The last check of the organisation was too short a time ago.
    TooSoon(RateLimited),
}

/// What [`start_check`] found: nothing left to fetch, or the website and
/// the code to fetch from it.
enum Start {
    Done(Checked),
    Fetch(CheckedAddress, String),
}

async fn start_check(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Start, Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    lock_for_owner(&mut tx, org, caller).await?;
    let current = read(&mut tx, caller, org).await?.ok_or_else(not_a_member)?;
    if current.verified_at.is_some() {
        return Ok(Start::Done(Checked::Verified(Box::new(current))));
    }
    if current.legal_notice.is_none() {
        return Err(Failure::refuse(
            Code::LegalNoticeMissing,
            "Set the legal notice first.",
        ));
    }
    let website = current.website.ok_or(Failure::refuse(
        Code::WebsiteMissing,
        "Name the website first.",
    ))?;
    let address = address(&website).ok_or(Failure::Internal("a stored website is no origin"))?;
    let (code, since): (String, Option<i64>) = sqlx::query_as(
        "SELECT website_code,
                floor(extract(epoch FROM clock_timestamp() - website_checked_at))::bigint
         FROM organisations.organisations WHERE id = $1",
    )
    .bind(&org[..])
    .fetch_one(&mut *tx)
    .await?;
    let wait = CHECK_EVERY.saturating_sub(since.unwrap_or(CHECK_EVERY));
    if let Ok(wait @ 1..) = u64::try_from(wait) {
        let refusal = RateLimited::new(Duration::from_secs(wait));
        return Ok(Start::Done(Checked::TooSoon(refusal)));
    }
    sqlx::query(
        "UPDATE organisations.organisations SET website_checked_at = clock_timestamp()
         WHERE id = $1",
    )
    .bind(&org[..])
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Start::Fetch(address, code))
}

/// Whether the file or the TXT record of the website holds `code`. If not, the
/// answer speaks of the file, which says more than a record that is not there.
async fn look(
    reader: &dyn WebsiteReader,
    egress: &Egress,
    address: &CheckedAddress,
    code: &str,
) -> Result<(), Failure> {
    // Both at once, so that a website that never answers leaves the request
    // of a check time to end.
    let (file, record) = tokio::join!(
        reader.read(address, egress),
        reader.has_record(address, code, egress),
    );
    if record == Ok(true) {
        return Ok(());
    }
    proves(file, code)
}

/// Looks for the code at the website and, if it finds it, verifies the
/// organisation. No transaction is open during the fetch, so afterwards the
/// caller must still be an owner and the code still the current one.
pub(crate) async fn check(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    reader: &dyn WebsiteReader,
    egress: &Egress,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Checked, Failure> {
    let (address, code) = match start_check(pool, standing, caller, org).await? {
        Start::Done(checked) => return Ok(checked),
        Start::Fetch(address, code) => (address, code),
    };
    look(reader, egress, &address, &code).await?;

    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    lock_for_owner(&mut tx, org, caller).await?;
    // Waits for a removal under way, which writes this table, and holds off a
    // new one: the website may have no row yet that both would lock.
    sqlx::query("LOCK TABLE organisations.held_websites IN SHARE MODE")
        .execute(&mut *tx)
        .await?;
    // Each code belongs to one website, so the code says which was checked.
    // The website may be verified for another organisation, which loses it:
    // the file shows who controls the website now.
    let verified = sqlx::query(
        "INSERT INTO organisations.verified_websites (website, organisation)
         SELECT website, id FROM organisations.organisations
         WHERE id = $1 AND website_code = $2 AND legal_entity IS NOT NULL
         ON CONFLICT (website) DO UPDATE
         SET organisation = excluded.organisation, verified_at = excluded.verified_at",
    )
    .bind(&org[..])
    .bind(&code)
    .execute(&mut *tx)
    .await?;
    if verified.rows_affected() == 0 {
        return Err(Failure::refuse(
            Code::WebsiteChanged,
            "The website or the legal notice changed during the check. Check again.",
        ));
    }
    // Only whoever proved the website gets here, so a stranger who names it
    // learns nothing.
    let held: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM organisations.held_websites w
                        JOIN organisations.organisations o
                        ON w.website = replace(o.website, '://www.', '://')
                        WHERE o.id = $1)",
    )
    .bind(&org[..])
    .fetch_one(&mut *tx)
    .await?;
    if held {
        return Err(Failure::refuse(
            Code::WebsiteHeld,
            "The hub verifies no organisation with this website now.",
        ));
    }
    let verified = read(&mut tx, caller, org).await?.ok_or_else(not_a_member)?;
    tx.commit().await?;
    Ok(Checked::Verified(Box::new(verified)))
}

/// Looks again at each verified website that is due, one after the other, so
/// that also after a pause of the hub no wave of requests leaves it. After two
/// weeks of looks without the code the verification ends. Several processes
/// may call it at once.
///
/// # Errors
///
/// Why the database failed. What is left waits for the next call.
pub async fn look_again(
    pool: &PgPool,
    reader: &dyn WebsiteReader,
    egress: &Egress,
) -> Result<(), String> {
    loop {
        match look_at_next(pool, reader, egress).await {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(failure) => return Err(failure.into_handler_error().to_string()),
        }
    }
}

/// Looks at the website that is due the longest, or returns `false`.
async fn look_at_next(
    pool: &PgPool,
    reader: &dyn WebsiteReader,
    egress: &Egress,
) -> Result<bool, Failure> {
    // The next look stands before this one begins, so no other process takes
    // the website, and one that stops the hub is not looked at again and again.
    let due: Option<(Vec<u8>, String, String)> = sqlx::query_as(
        "UPDATE organisations.verified_websites v SET next_look_at = DEFAULT
         FROM organisations.organisations o
         WHERE o.id = v.organisation AND v.website = (
             SELECT website FROM organisations.verified_websites
             WHERE next_look_at <= now()
             ORDER BY next_look_at LIMIT 1 FOR UPDATE SKIP LOCKED)
         RETURNING o.id, o.website, o.website_code",
    )
    .fetch_optional(pool)
    .await?;
    let Some((org, website, code)) = due else {
        return Ok(false);
    };
    let address = address(&website).ok_or(Failure::Internal("a stored website is no origin"))?;
    let found = match look(reader, egress, &address, &code).await {
        Ok(()) => true,
        // The hub could not look, which says nothing of the website.
        Err(
            Failure::Internal(_)
            | Failure::Refused {
                code: Code::WebsiteCheckBusy,
                ..
            },
        ) => return Ok(true),
        Err(_) => false,
    };
    let mut tx = pool.begin().await?;
    // Nothing to count once the owner named another website meanwhile.
    let failed: Option<i16> = sqlx::query_scalar(
        "UPDATE organisations.verified_websites v
         SET failed_looks = CASE WHEN $3 THEN 0 ELSE v.failed_looks + 1 END
         FROM organisations.organisations o
         WHERE v.organisation = $1 AND o.id = $1 AND o.website_code = $2
         RETURNING v.failed_looks",
    )
    .bind(&org)
    .bind(&code)
    .bind(found)
    .fetch_optional(&mut *tx)
    .await?;
    match failed {
        Some(1 | REMINDER) => tell_owners(&mut tx, &org, false).await?,
        Some(LOOKS_UNTIL_THE_END..) => {
            sqlx::query("DELETE FROM organisations.verified_websites WHERE organisation = $1")
                .bind(&org)
                .execute(&mut *tx)
                .await?;
            tell_owners(&mut tx, &org, true).await?;
        }
        _ => {}
    }
    tx.commit().await?;
    Ok(true)
}

/// Tells each owner that the hub found no code at the website, or with `ended`
/// that the verification ended.
async fn tell_owners(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8],
    ended: bool,
) -> Result<(), Failure> {
    let owners: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM organisations.members WHERE organisation = $1 AND role = $2",
    )
    .bind(org)
    .bind(ROLE_OWNER)
    .fetch_all(&mut **tx)
    .await?;
    let events = owners.iter().map(|owner| WebsiteUnproven {
        organisation: hex(org),
        account: hex(owner),
        ended,
    });
    publish_all(tx, &events.collect::<Vec<_>>())
        .await
        .map_err(unpublished)?;
    Ok(())
}
