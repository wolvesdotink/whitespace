//! The terms of a collaboration, and a side's signature under them.
//!
//! This module is the reference implementation of
//! `docs/protocol/collaborations.md`. Two accounts agree on parts that
//! either of them delivers: posts and stories, each with its last day.
//! Every change of the [`Terms`] is a new version with its own number, and
//! the terms id is the content id of the exact bytes, so a signature covers
//! one version and no other.
//!
//! Each side signs a [`TermsSignature`] with a device key of the person who
//! acts. It carries the terms, so whoever holds it has the words also
//! without the hub. Section 7.1 of the specification says what else a side
//! keeps to check it then.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::post::{DirectoryAnswers, KeyStatus};
//! use ws_protocol::terms::{
//!     Part, PartKind, Payment, Side, SignedTerms, Terms, TermsFields, TermsSignature,
//! };
//! use ws_protocol::{AccountId, UnixTime};
//!
//! let studio = AccountId::from_bytes([1; 16]);
//! let photographer = AccountId::from_bytes([2; 16]);
//! // The hub encodes a version from the fields that a side sends.
//! let written = Terms::new(TermsFields {
//!     request: [7; 16],
//!     number: 1,
//!     sides: [studio, photographer],
//!     owner: Side::Second,
//!     answer_days: 7,
//!     change_rounds: 2,
//!     public_days: 30,
//!     shares_figures: false,
//!     title: "Harbour at night".to_owned(),
//!     agreed: String::new(),
//!     parts: vec![Part {
//!         kind: PartKind::Post,
//!         by: Side::Second,
//!         last_day: 20_900,
//!         shows: "Ten photos of the harbour.".to_owned(),
//!         price: Some(50_000),
//!     }],
//!     payment: Some(Payment { payer: Side::First, commission_rate: 500 }),
//!     monthly: None,
//!     extensions: Vec::new(),
//! })?;
//!
//! // An app shows the terms from the bytes that it signs, and signs none
//! // that break a rule.
//! let terms = Terms::from_bytes(written.as_bytes())?;
//! assert_eq!(terms.check_agreeable(), Ok(()));
//! let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let now = UnixTime::from_secs(1_800_000_000);
//! let id = terms.id();
//! let signed = TermsSignature::new(photographer, Side::Second, now, terms).sign(&device_key)?;
//!
//! // The hub verifies it when it receives it.
//! let directory = DirectoryAnswers::from_hub_records()
//!     .with_device_key(device_key.verifying_key(), photographer, KeyStatus::Active);
//! let verified = SignedTerms::from_bytes(signed.as_bytes())?.verify(
//!     &directory,
//!     &photographer,
//!     (&id, Side::Second),
//!     now,
//!     now,
//! )?;
//! assert!(verified.contents().signs_for_itself());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What callers must still do
//!
//! - Show the terms from the bytes that are signed ([`Terms::from_bytes`]),
//!   never from another answer of the hub.
//! - Take terms as agreed only with a verified signature of each side under
//!   the same terms id, and only while no version with a higher number is
//!   signed by both.
//! - On the hub, and in the app before it signs, run
//!   [`Terms::check_agreeable`].
//! - On the hub, check that whoever signs for an organisation may.
//! - In the app, refuse a signature for a person by anybody else, and one
//!   for an organisation by its own account
//!   ([`TermsSignature::signs_for_itself`]). The terms do not say which side
//!   is an organisation, so [`SignedTerms::verify`] cannot.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{
        MAX_PAYLOAD_LEN, MAX_TERMS_AGREED_CLUSTERS, MAX_TERMS_ANSWER_DAYS, MAX_TERMS_CHANGE_ROUNDS,
        MAX_TERMS_PART_CLUSTERS, MAX_TERMS_PARTS, MAX_TERMS_PRICE, MAX_TERMS_PUBLIC_DAYS,
        MAX_TERMS_TITLE_CLUSTERS, MIN_TERMS_ANSWER_DAYS, MIN_TERMS_PRICE,
    },
    object::{
        Extension, normalize_extensions, read_extensions, read_extensions_beside, write_extensions,
    },
    post::{
        DirectoryAnswers, PublishCode,
        text::{check_format, check_publishable, read_text},
    },
};

/// The version of the terms this crate reads and writes.
pub const TERMS_VERSION: u8 = 1;

/// The version of the signature payload this crate reads and writes.
pub const TERMS_SIGNATURE_VERSION: u8 = 1;

/// The extension type that holds the [`Payment`] and the prices (section 5.4
/// of the specification). It is even, so critical: a reader that does not know
/// it refuses the terms rather than show paid work as work without a price.
const PRICES: u16 = 2;

/// The extension type that holds the [`Monthly`] of a partnership (section 5.7
/// of the specification). Critical for the same reason.
const MONTHLY: u16 = 4;

/// The whole of a price, in the unit of [`Payment::commission_rate`].
const WHOLE: u16 = 10_000;

/// One of the two sides of the terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// The side named first. Code 1.
    First,
    /// The side named second. Code 2.
    Second,
}

impl Side {
    /// The code on the wire.
    pub const fn code(self) -> u8 {
        match self {
            Self::First => 1,
            Self::Second => 2,
        }
    }

    /// The side with this code.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for any other code.
    pub const fn from_code(code: u8) -> Result<Self, Error> {
        match code {
            1 => Ok(Self::First),
            2 => Ok(Self::Second),
            _ => Err(Error::Malformed),
        }
    }
}

/// What a part of the terms becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartKind {
    /// A post. Code 1.
    Post,
    /// A story. Code 2.
    Story,
}

impl PartKind {
    /// The code on the wire.
    pub const fn code(self) -> u8 {
        match self {
            Self::Post => 1,
            Self::Story => 2,
        }
    }

    /// The kind with this code.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for any other code. Another kind needs a new
    /// version: nobody may sign for a part their app cannot show.
    pub const fn from_code(code: u8) -> Result<Self, Error> {
        match code {
            1 => Ok(Self::Post),
            2 => Ok(Self::Story),
            _ => Err(Error::Malformed),
        }
    }
}

/// One part of the terms: a post or a story that a side delivers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Part {
    /// What it becomes.
    pub kind: PartKind,
    /// Who delivers it.
    pub by: Side,
    /// The last day on which it goes live, in days since 1970-01-01, in UTC. 0
    /// in a partnership, which owes the part in each month.
    pub last_day: u32,
    /// What it shows.
    pub shows: String,
    /// What the payer pays for it, in euro cents, or `None` for a part without
    /// a price.
    pub price: Option<u32>,
}

/// Who pays for the parts with a price, and what the platform keeps of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Payment {
    /// The side that pays. It delivers no part with a price.
    pub payer: Side,
    /// The platform's commission in hundredths of a percent of each price, at
    /// most 10,000. Of one price it is rounded down to a whole cent.
    pub commission_rate: u16,
}

/// What makes terms a partnership: one side pays a fee for each month in
/// advance, and the other delivers all parts in each month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Monthly {
    /// The side that pays. It delivers no part, and is the [`owner`], since a
    /// partnership has no project.
    ///
    /// [`owner`]: TermsFields::owner
    pub payer: Side,
    /// As [`Payment::commission_rate`], of the fee of each month.
    pub commission_rate: u16,
    /// The fee of one month, in euro cents.
    pub fee: u32,
    /// The last day on which a month begins, in days since 1970-01-01, in UTC,
    /// or `None` for a partnership without an end.
    pub last_start: Option<u32>,
}

/// The fields of [`Terms`], before [`Terms::new`] checks them. Section 5 of
/// the specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TermsFields {
    /// The id of the request the terms follow.
    pub request: [u8; 16],
    /// The number of this version of the terms, from 1.
    pub number: u32,
    /// The accounts of the two sides.
    pub sides: [AccountId; 2],
    /// Who owns the project that the second signature creates.
    pub owner: Side,
    /// In how many days the other side answers a draft. 0 in a partnership,
    /// which has no drafts.
    pub answer_days: u8,
    /// How often it may ask for changes. 0 in a partnership.
    pub change_rounds: u8,
    /// How many days a part that is a post stays public at least, from its
    /// publication. It says nothing about a story.
    pub public_days: u16,
    /// Whether the side that delivers a part shares its figures.
    pub shares_figures: bool,
    /// The title, which becomes the name of the project.
    pub title: String,
    /// What else they agree on. May be empty.
    pub agreed: String,
    /// The parts, in the order the sides gave them.
    pub parts: Vec<Part>,
    /// There if a part has a price.
    pub payment: Option<Payment>,
    /// There if the terms are a partnership.
    pub monthly: Option<Monthly>,
    /// The extensions that this version does not know.
    pub extensions: Vec<Extension>,
}

/// One version of the terms, which follow the format of section 5 of the
/// specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Terms {
    fields: TermsFields,
    bytes: Box<[u8]>,
}

impl Terms {
    /// Checks `fields` and sorts their extensions by type.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a version number 0, two sides that are the
    /// same account, no part, an empty title or text of a part, a text that
    /// breaks the format rule, prices that break a rule of section 5.4, a
    /// partnership that breaks one of section 5.7, or an extension type given
    /// twice.
    /// [`Error::OverLimit`] for more than [`MAX_TERMS_PARTS`] parts, a text
    /// longer than its length field holds, or terms longer than a payload.
    pub fn new(mut fields: TermsFields) -> Result<Self, Error> {
        fields.extensions = normalize_extensions(fields.extensions)?;
        let [first, second] = &fields.sides;
        if fields.number == 0 || first == second || fields.parts.is_empty() {
            return Err(Error::Malformed);
        }
        if fields.parts.len() > MAX_TERMS_PARTS {
            return Err(Error::OverLimit);
        }
        check_payment(&fields)?;
        let shown = fields.parts.iter().map(|part| &part.shows);
        for text in shown.chain([&fields.title]) {
            if text.is_empty() {
                return Err(Error::Malformed);
            }
            check_format(text)?;
        }
        check_format(&fields.agreed)?;
        let mut w = Writer::new();
        write_terms(&fields, &mut w)?;
        let bytes = w.into_vec().into_boxed_slice();
        if bytes.len() > MAX_PAYLOAD_LEN {
            return Err(Error::OverLimit);
        }
        Ok(Self { fields, bytes })
    }

    /// Reads terms from their exact bytes.
    ///
    /// # Errors
    ///
    /// The parse errors of section 5 of the specification:
    /// [`Error::UnknownVersion`], [`Error::Malformed`],
    /// [`Error::OverLimit`] and [`Error::UnknownCriticalExtension`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != TERMS_VERSION {
            return Err(Error::UnknownVersion);
        }
        let request = r.array()?;
        let number = r.u32()?;
        let sides = [
            AccountId::from_bytes(r.array()?),
            AccountId::from_bytes(r.array()?),
        ];
        let owner = Side::from_code(r.u8()?)?;
        let answer_days = r.u8()?;
        let change_rounds = r.u8()?;
        let public_days = r.u16()?;
        let shares_figures = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed),
        };
        let title = read_string(&mut r)?;
        let agreed = read_string(&mut r)?;
        let count = usize::from(r.u8()?);
        if count > MAX_TERMS_PARTS {
            return Err(Error::OverLimit);
        }
        let mut parts = Vec::with_capacity(count);
        for _ in 0..count {
            parts.push(Part {
                kind: PartKind::from_code(r.u8()?)?,
                by: Side::from_code(r.u8()?)?,
                last_day: r.u32()?,
                shows: read_string(&mut r)?,
                price: None,
            });
        }
        let mut extensions = read_extensions_beside(&mut r, &[PRICES, MONTHLY])?;
        r.finish()?;
        let (mut payment, mut monthly) = (None, None);
        for extension in &extensions {
            match extension.kind() {
                PRICES => payment = Some(read_prices(extension.value(), &mut parts)?),
                MONTHLY => monthly = Some(read_monthly(extension.value())?),
                _ => {}
            }
        }
        extensions.retain(|e| !matches!(e.kind(), PRICES | MONTHLY));
        Self::new(TermsFields {
            request,
            number,
            sides,
            owner,
            answer_days,
            change_rounds,
            public_days,
            shares_figures,
            title,
            agreed,
            parts,
            payment,
            monthly,
            extensions,
        })
    }

    /// The exact bytes the sides sign.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The terms id: the content id of the exact bytes.
    pub fn id(&self) -> ContentId {
        ContentId::of(&self.bytes)
    }

    /// The fields.
    pub fn fields(&self) -> &TermsFields {
        &self.fields
    }

    /// The account of `side`.
    pub fn account(&self, side: Side) -> AccountId {
        let [first, second] = self.fields.sides;
        match side {
            Side::First => first,
            Side::Second => second,
        }
    }

    /// Checks the rule the hub applies before it stores a version, and the
    /// app before it signs one: section 6 of the specification. Reading
    /// terms does not apply it, so a later change of a limit leaves what was
    /// signed readable.
    ///
    /// # Errors
    ///
    /// The first rule that fails: [`PublishCode::OutOfRange`] for a number, a
    /// price or a fee, or for an extension, which no app of version 1 can show;
    /// [`PublishCode::InvalidFormat`] for a line break in the title; then, for
    /// the title, what else is agreed and each part, the publish rule of the
    /// text of posts and [`PublishCode::TooLong`].
    pub fn check_agreeable(&self) -> Result<(), PublishCode> {
        let fields = &self.fields;
        let fee = fields.monthly.map(|monthly| monthly.fee);
        let prices = fields.parts.iter().filter_map(|part| part.price);
        let mut prices = prices.chain(fee);
        // A partnership has no drafts to answer, see section 5.7.
        let answer_days = MIN_TERMS_ANSWER_DAYS..=MAX_TERMS_ANSWER_DAYS;
        if fee.is_none() && !answer_days.contains(&fields.answer_days)
            || fields.change_rounds > MAX_TERMS_CHANGE_ROUNDS
            || fields.public_days > MAX_TERMS_PUBLIC_DAYS
            || prices.any(|price| !(MIN_TERMS_PRICE..=MAX_TERMS_PRICE).contains(&price))
            || !fields.extensions.is_empty()
        {
            return Err(PublishCode::OutOfRange);
        }
        if fields.title.contains('\n') {
            return Err(PublishCode::InvalidFormat);
        }
        let parts = fields.parts.iter();
        let texts = [
            (&fields.title, MAX_TERMS_TITLE_CLUSTERS),
            (&fields.agreed, MAX_TERMS_AGREED_CLUSTERS),
        ]
        .into_iter()
        .chain(parts.map(|part| (&part.shows, MAX_TERMS_PART_CLUSTERS)));
        for (text, max) in texts {
            if check_publishable(text)? > max {
                return Err(PublishCode::TooLong);
            }
        }
        Ok(())
    }
}

fn read_string(r: &mut Reader<'_>) -> Result<String, Error> {
    let len = usize::from(r.u16()?);
    Ok(read_text(r.bytes(len)?)?.into())
}

fn write_string(text: &str, w: &mut Writer) -> Result<(), Error> {
    w.u16(narrow(text.len())?);
    w.bytes(text.as_bytes());
    Ok(())
}

fn write_terms(fields: &TermsFields, w: &mut Writer) -> Result<(), Error> {
    w.u8(TERMS_VERSION);
    w.bytes(&fields.request);
    w.u32(fields.number);
    for side in &fields.sides {
        w.bytes(side.as_bytes());
    }
    w.u8(fields.owner.code());
    w.u8(fields.answer_days);
    w.u8(fields.change_rounds);
    w.u16(fields.public_days);
    w.u8(u8::from(fields.shares_figures));
    write_string(&fields.title, w)?;
    write_string(&fields.agreed, w)?;
    w.u8(narrow(fields.parts.len())?);
    for part in &fields.parts {
        w.u8(part.kind.code());
        w.u8(part.by.code());
        w.u32(part.last_day);
        write_string(&part.shows, w)?;
    }
    let mut extensions = fields.extensions.clone();
    if let Some(payment) = fields.payment {
        extensions.push(write_prices(payment, &fields.parts));
    }
    extensions.extend(fields.monthly.map(write_monthly));
    write_extensions(&normalize_extensions(extensions)?, w)
}

/// The rules of sections 5.4 and 5.7 of the specification, so that the same
/// words have one encoding, and nobody pays themselves.
fn check_payment(fields: &TermsFields) -> Result<(), Error> {
    let mut paid = fields.parts.iter().filter(|part| part.price.is_some());
    let hold = match (fields.payment, fields.monthly) {
        (Some(_), Some(_)) => false,
        (None, None) => paid.next().is_none(),
        (None, Some(monthly)) => {
            let mut parts = fields.parts.iter();
            monthly.commission_rate <= WHOLE
                && monthly.fee != 0
                && monthly.last_start != Some(0)
                && (fields.owner, fields.answer_days, fields.change_rounds) == (monthly.payer, 0, 0)
                && paid.next().is_none()
                && parts.all(|part| part.by != monthly.payer && part.last_day == 0)
        }
        (Some(payment), None) => {
            payment.commission_rate <= WHOLE
                && paid.clone().next().is_some()
                && paid.all(|part| part.price != Some(0) && part.by != payment.payer)
        }
    };
    if hold { Ok(()) } else { Err(Error::Malformed) }
}

/// Reads the extension [`PRICES`], and gives each of `parts` its price.
fn read_prices(value: &[u8], parts: &mut [Part]) -> Result<Payment, Error> {
    let mut r = Reader::new(value);
    let payment = Payment {
        payer: Side::from_code(r.u8()?)?,
        commission_rate: r.u16()?,
    };
    for part in parts {
        part.price = Some(r.u32()?).filter(|price| *price != 0);
    }
    r.finish()?;
    Ok(payment)
}

fn write_prices(payment: Payment, parts: &[Part]) -> Extension {
    let mut w = Writer::new();
    w.u8(payment.payer.code());
    w.u16(payment.commission_rate);
    for part in parts {
        w.u32(part.price.unwrap_or(0));
    }
    Extension::of_known_type(PRICES, &w.into_vec())
}

/// Reads the extension [`MONTHLY`].
fn read_monthly(value: &[u8]) -> Result<Monthly, Error> {
    let mut r = Reader::new(value);
    let monthly = Monthly {
        payer: Side::from_code(r.u8()?)?,
        commission_rate: r.u16()?,
        fee: r.u32()?,
        last_start: Some(r.u32()?).filter(|day| *day != 0),
    };
    r.finish()?;
    Ok(monthly)
}

fn write_monthly(monthly: Monthly) -> Extension {
    let mut w = Writer::new();
    w.u8(monthly.payer.code());
    w.u16(monthly.commission_rate);
    w.u32(monthly.fee);
    w.u32(monthly.last_start.unwrap_or(0));
    Extension::of_known_type(MONTHLY, &w.into_vec())
}

/// A side's signature under one version of the terms, made with a device key
/// of the person who acts. Section 7 of the specification.
///
/// What a valid one says: the holder of that device key agreed, for this
/// side, to exactly these terms, and claims to have done so at the signing
/// time by its own clock. It does not say that this person may act for an
/// organisation: the hub knows that, and no verifier can check it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TermsSignature {
    account: AccountId,
    side: Side,
    signed_at: UnixTime,
    terms: Terms,
    extensions: Vec<Extension>,
}

/// An envelope with a side's signature that has not been verified.
pub type SignedTerms = Signed<TermsSignature>;

/// A side's signature whose signer, account, terms and time have been
/// verified.
pub type VerifiedTerms = Verified<TermsSignature>;

impl TermsSignature {
    /// The signature of the person `account` for `side` under `terms`, with
    /// no extensions.
    pub fn new(account: AccountId, side: Side, signed_at: UnixTime, terms: Terms) -> Self {
        Self {
            account,
            side,
            signed_at,
            terms,
            extensions: Vec::new(),
        }
    }

    /// The account of the person who signed.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The side they signed for.
    pub fn side(&self) -> Side {
        self.side
    }

    /// Whether the person who signed is the side. Otherwise the side is an
    /// organisation they signed for.
    pub fn signs_for_itself(&self) -> bool {
        self.terms.account(self.side) == self.account
    }

    /// When the device signed, by its own clock.
    pub fn signed_at(&self) -> UnixTime {
        self.signed_at
    }

    /// The terms.
    pub fn terms(&self) -> &Terms {
        &self.terms
    }

    /// The extensions of the signature, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`].
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs with a device key of the person.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, key: &SigningKey) -> Result<SignedTerms, Error> {
        envelope::sign(self, key)
    }
}

impl Sealed for TermsSignature {}

impl Codec for TermsSignature {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(TERMS_SIGNATURE_VERSION);
        w.bytes(self.account.as_bytes());
        w.u8(self.side.code());
        w.u64(self.signed_at.as_secs());
        w.u32(narrow(self.terms.bytes.len())?);
        w.bytes(&self.terms.bytes);
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != TERMS_SIGNATURE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let side = Side::from_code(r.u8()?)?;
        let signed_at = UnixTime::from_secs(r.u64()?);
        let len = usize::try_from(r.u32()?).map_err(|_| Error::Malformed)?;
        let terms = Terms::from_bytes(r.bytes(len)?)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            side,
            signed_at,
            terms,
            extensions,
        })
    }
}

impl Structure for TermsSignature {
    const STRUCTURE_TYPE: StructureType = StructureType::TermsSignature;
}

impl Signed<TermsSignature> {
    /// Verifies a side's signature: section 8 of the specification.
    ///
    /// `expected` is the terms id the caller shows, and the side whose
    /// signature it is. `account` is the person who signed: the side itself
    /// if it is a person, otherwise the member whom the hub names.
    /// `received_at` is when the hub received the signature.
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`], and holds at `now`.
    ///
    /// # Errors
    ///
    /// In this order:
    ///
    /// 1. [`Error::WrongSigner`] if `directory` lists no device key of
    ///    `account` for the signer key id, or the hub recorded its
    ///    revocation at or before `received_at`.
    /// 2. The envelope errors ([`Error::WrongStructureType`],
    ///    [`Error::UnsupportedAlgorithm`], [`Error::BadSignature`]) and the
    ///    payload errors.
    /// 3. [`Error::WrongAccount`] if it names another person.
    /// 4. [`Error::TermsMismatch`] if it covers other terms, or is for the
    ///    other side.
    /// 5. [`Error::NotYetValid`] if signed at is more than the allowed clock
    ///    skew after `now`.
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: &AccountId,
        expected: (&ContentId, Side),
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<VerifiedTerms, Error> {
        let signer = directory
            .device_key(&self.signer_key_id())
            .ok_or(Error::WrongSigner)?;
        if signer.account() != *account {
            return Err(Error::WrongSigner);
        }
        signer.check_received(received_at)?;
        let signature = envelope::open_with(self, Ok(signer.key()))?;
        if signature.account != *account {
            return Err(Error::WrongAccount);
        }
        let (terms, side) = expected;
        if signature.terms.id() != *terms || signature.side != side {
            return Err(Error::TermsMismatch);
        }
        check_not_future(signature.signed_at, now)?;
        Ok(Verified::new(self.clone(), signature))
    }
}
