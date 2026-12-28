//! What an app reads of the terms of a collaboration
//! (`docs/protocol/collaborations.md`).

use ws_protocol::terms::{Side, Terms};

use crate::encoding::hex;
use crate::error::{ErrorCode, Result};

/// One version of the terms, as an app shows it. A side is written as its
/// code in the signed bytes: 1 for the first, 2 for the second.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CollaborationTerms {
    /// The terms id, 66 lowercase hex digits.
    pub terms_id_text: String,
    /// The id of the request the terms follow, 32 lowercase hex digits.
    pub request_text: String,
    /// The number of this version, from 1.
    pub number: u32,
    /// The account id of the first side, 32 lowercase hex digits.
    pub first_text: String,
    /// The account id of the second side, 32 lowercase hex digits.
    pub second_text: String,
    /// The side that owns the project.
    pub owner: u8,
    /// In how many days the other side answers a draft.
    pub answer_days: u8,
    /// How often it may ask for changes.
    pub change_rounds: u8,
    /// How many days a part that is a post stays public at least, from its
    /// publication. It says nothing about a story.
    pub public_days: u16,
    /// Whether the side that delivers a part shares its likes and views.
    pub shares_figures: bool,
    /// The title.
    pub title: String,
    /// What else they agree on. May be empty.
    pub agreed: String,
    /// The parts, in order.
    pub parts: Vec<TermsPart>,
    /// The side that pays for the parts with a price, if one has one, or for
    /// each month of a partnership.
    pub payer: Option<u8>,
    /// The platform's commission in hundredths of a percent of each price or
    /// fee, of which it is rounded down to a whole cent.
    /// There with `payer`.
    pub commission_rate: Option<u16>,
    /// What `payer` pays for each month in euro cents, if the terms are a
    /// partnership. The parts then say what each month owes: none has a price,
    /// and `last_day` says nothing.
    pub monthly_fee: Option<u32>,
    /// The last day on which a month of a partnership begins, in days since
    /// 1970-01-01, in UTC, if it has one.
    pub last_start: Option<u32>,
}

/// One part of the terms.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TermsPart {
    /// 1 for a post, 2 for a story.
    pub kind: u8,
    /// The side that delivers it.
    pub by: u8,
    /// The last day on which it goes live, in days since 1970-01-01, in UTC.
    pub last_day: u32,
    /// What it shows.
    pub shows: String,
    /// Its price in euro cents, if it has one.
    pub price: Option<u32>,
}

/// A side's signature that passed every check of section 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VerifiedTermsSignature {
    /// When the device of the person says it signed.
    pub signed_at: u64,
    /// Whether the person is the side. If not, refuse the signature for a side
    /// that is a person. If so, refuse it for an organisation, whose own
    /// account never signs. For an organisation only the hub says that the
    /// person may sign, so show who signed.
    pub for_itself: bool,
}

/// The side an argument names.
pub(crate) fn side(code: u8) -> Result<Side> {
    Side::from_code(code).map_err(|_| ErrorCode::InvalidInput.into())
}

/// Reads one version of the terms from its exact bytes. Show the terms from
/// here, and give the same bytes to [`Session::sign_terms`](crate::Session::sign_terms) and
/// [`ViewerState::verify_terms`](crate::ViewerState::verify_terms).
///
/// # Errors
///
/// The parse errors of section 5.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_terms(terms: &[u8]) -> Result<CollaborationTerms> {
    let terms = Terms::from_bytes(terms)?;
    let fields = terms.fields();
    let (payment, monthly) = (fields.payment, fields.monthly);
    let of_parts = payment.map(|payment| (payment.payer, payment.commission_rate));
    let paid = of_parts.or(monthly.map(|monthly| (monthly.payer, monthly.commission_rate)));
    let account = |side| hex(terms.account(side).as_bytes());
    Ok(CollaborationTerms {
        terms_id_text: terms.id().to_text(),
        request_text: hex(&fields.request),
        number: fields.number,
        first_text: account(Side::First),
        second_text: account(Side::Second),
        owner: fields.owner.code(),
        answer_days: fields.answer_days,
        change_rounds: fields.change_rounds,
        public_days: fields.public_days,
        shares_figures: fields.shares_figures,
        title: fields.title.clone(),
        agreed: fields.agreed.clone(),
        parts: fields
            .parts
            .iter()
            .map(|part| TermsPart {
                kind: part.kind.code(),
                by: part.by.code(),
                last_day: part.last_day,
                shows: part.shows.clone(),
                price: part.price,
            })
            .collect(),
        payer: paid.map(|(payer, _)| payer.code()),
        commission_rate: paid.map(|(_, rate)| rate),
        monthly_fee: monthly.map(|monthly| monthly.fee),
        last_start: monthly.and_then(|monthly| monthly.last_start),
    })
}
