//! Approval of a new device by one that is signed in (identity section 22),
//! and the QR code between them.

use core::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use ws_crypto::{DecapsulationKey, SigningKey, random_bytes};
use ws_protocol::UnixTime;
use ws_protocol::identity::{
    self, APPROVAL_KEM_ALGORITHM, ApprovalCode, Audience, DEVICE_KEY_ALGORITHM, ShownBy,
};
use zeroize::Zeroizing;

use crate::encoding::{self, hex};
use crate::error::{ErrorCode, Result};
use crate::{RootKey, Session};

/// The modules on a side of the QR code that [`draw_code`] draws.
pub const CODE_SIDE: usize = ws_qr::SIDE;

/// What a scanned approval code says before anybody opens its box.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ScannedCode {
    /// The name of the box, as the hub's paths write it: 64 lowercase hex
    /// digits.
    pub box_name: String,
    /// Whether a new device shows the code. Otherwise one that is signed in
    /// does.
    pub shown_by_new_device: bool,
}

/// Reads the text of an approval code.
///
/// # Errors
///
/// [`Malformed`](ErrorCode::Malformed) for a text that is no approval code,
/// and [`UnknownVersion`](ErrorCode::UnknownVersion) for one of a newer
/// version.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_approval_code(text: &str) -> Result<ScannedCode> {
    let code = ApprovalCode::from_text(text)?;
    Ok(ScannedCode {
        box_name: hex(&code.box_name()),
        shown_by_new_device: code.shown_by() == ShownBy::NewDevice,
    })
}

/// The QR code for `text`, which is that of an approval code: [`CODE_SIDE`] rows of as many
/// modules, 1 for a dark one and 0 for a light one. Whoever shows it leaves
/// four light modules around it, and shows it dark on light.
///
/// # Errors
///
/// [`InvalidInput`](ErrorCode::InvalidInput) for a text of more than 154
/// characters, or with one outside of a QR code's alphanumeric mode. Any other
/// text is drawn, whatever it says.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn draw_code(text: &str) -> Result<Vec<u8>> {
    let modules = ws_qr::draw(text).ok_or(ErrorCode::InvalidInput)?;
    Ok(modules.into_iter().map(u8::from).collect())
}

/// The text of such a QR code in the picture of a camera, or `None`.
///
/// `luma` holds the brightness of each pixel, row by row without a gap. A
/// picture of another size than `width` times `height`, or of more than four
/// million pixels, has no code.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_code(luma: &[u8], width: u32, height: u32) -> Option<String> {
    ws_qr::read(luma, width.try_into().ok()?, height.try_into().ok()?)
}

/// A device that wants in, with the keys it made for this.
///
/// It has no stored form: a device that gives up drops it.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct NewDevice {
    // Learns that the nonce is the right one. A lock, not `&mut self`: binding
    // generators hand out shared handles.
    device: Mutex<identity::NewDevice>,
    audience: Audience,
}

impl NewDevice {
    fn with(
        hub_root_key: &[u8],
        make: impl FnOnce(
            Audience,
            SigningKey,
            DecapsulationKey,
        ) -> core::result::Result<identity::NewDevice, ws_protocol::Error>,
    ) -> Result<Self> {
        let audience = encoding::hub_audience(hub_root_key)?;
        let device_key = SigningKey::generate(DEVICE_KEY_ALGORITHM)?;
        let receiving_key = DecapsulationKey::generate(APPROVAL_KEM_ALGORITHM)?;
        Ok(Self {
            device: Mutex::new(make(audience, device_key, receiving_key)?),
            audience,
        })
    }

    fn device(&self) -> MutexGuard<'_, identity::NewDevice> {
        // Nothing panics while holding the lock.
        self.device.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl NewDevice {
    /// A new device that shows the code itself, for the hub whose root key is
    /// `hub_root_key`.
    ///
    /// # Errors
    ///
    /// Those of the hub root key as for [`Session::generate`], and
    /// [`Randomness`](ErrorCode::Randomness).
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn show(hub_root_key: &[u8]) -> Result<Self> {
        let secret = random_bytes()?;
        Self::with(hub_root_key, |audience, device_key, receiving_key| {
            identity::NewDevice::show(audience, secret, device_key, receiving_key)
        })
    }

    /// A new device that scanned the code of one that is signed in.
    ///
    /// # Errors
    ///
    /// Those of [`show`](Self::show) and [`read_approval_code`], and
    /// [`WrongStructureType`](ErrorCode::WrongStructureType) if another new
    /// device shows the code.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn scan(code: &str, hub_root_key: &[u8]) -> Result<Self> {
        let code = ApprovalCode::from_text(code)?;
        Self::with(hub_root_key, |audience, device_key, receiving_key| {
            identity::NewDevice::scan(audience, code, device_key, receiving_key)
        })
    }

    /// The text of the code, for a device that shows it. Whoever reads it can
    /// take part in the approval, so it goes nowhere but on the screen.
    pub fn code(&self) -> String {
        self.device().code().to_text().to_string()
    }

    /// The name of the box, 64 lowercase hex digits.
    pub fn box_name(&self) -> String {
        hex(&self.device().code().box_name())
    }

    /// The first message for the box.
    pub fn offer(&self) -> Vec<u8> {
        self.device().offer().to_vec()
    }

    /// The six digits that the person types on the other device. For a device
    /// that scanned: `nonce` is the second message in the box.
    ///
    /// # Errors
    ///
    /// [`HashMismatch`](ErrorCode::HashMismatch) if somebody else put the
    /// nonce there, and [`WrongStructureType`](ErrorCode::WrongStructureType)
    /// on a device that shows the code.
    pub fn digits(&self, nonce: &[u8]) -> Result<String> {
        Ok(self.device().digits(nonce)?)
    }

    /// Opens the last message in the box.
    ///
    /// # Errors
    ///
    /// [`HashMismatch`](ErrorCode::HashMismatch) on a device that scanned the
    /// code and has not shown its [`digits`](Self::digits) yet,
    /// [`BadSignature`](ErrorCode::BadSignature) for an answer to another
    /// device or a changed one, the errors of a device certificate, and
    /// [`WrongSigner`](ErrorCode::WrongSigner) for a certificate of another
    /// device key.
    pub fn open_answer(&self, answer: &[u8], system_time: u64) -> Result<ApprovedDevice> {
        let now = UnixTime::from_secs(system_time);
        let device = self.device();
        let approved = device.open_answer(answer, now)?;
        Ok(ApprovedDevice {
            approved,
            audience: self.audience,
            seed: Zeroizing::new(*device.device_key().export_seed()),
        })
    }
}

impl fmt::Debug for NewDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.device().fmt(f)
    }
}

/// A new device that somebody let in. The hub does not know it yet.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ApprovedDevice {
    approved: identity::Approved,
    audience: Audience,
    seed: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for ApprovedDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.approved.fmt(f)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ApprovedDevice {
    /// The account that the device is in, 16 bytes. Whoever photographed the
    /// code can answer with an account of theirs, so the person has to see
    /// whose it is.
    pub fn account(&self) -> Vec<u8> {
        self.approved.account.as_bytes().to_vec()
    }

    /// The encoded root key that signed the certificate. The caller compares
    /// it with the one that the key directory names for the account.
    pub fn root_key(&self) -> Vec<u8> {
        self.approved.root_key.as_bytes().to_vec()
    }

    /// The certificate of the device key, for
    /// [`Session::add_device_body`](crate::Session::add_device_body).
    pub fn certificate(&self) -> Vec<u8> {
        self.approved.certificate.as_bytes().to_vec()
    }

    /// The session of the device.
    pub fn session(&self) -> Session {
        let key = SigningKey::from_random_seed(DEVICE_KEY_ALGORITHM, &self.seed);
        Session::new(self.approved.account, self.audience, key)
    }
}

/// On the device that is signed in: the new device that stands before the
/// person.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct OfferedDevice {
    device: identity::OfferedDevice,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl OfferedDevice {
    /// The device that shows `code`, from the first message in its box.
    ///
    /// # Errors
    ///
    /// Those of [`read_approval_code`] and of the hub root key,
    /// [`WrongStructureType`](ErrorCode::WrongStructureType) if a device that
    /// is signed in shows the code,
    /// [`HashMismatch`](ErrorCode::HashMismatch) if another device made the
    /// offer, and [`BadSignature`](ErrorCode::BadSignature) if it was made for
    /// another hub.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn from_code(code: &str, offer: &[u8], hub_root_key: &[u8]) -> Result<Self> {
        let audience = encoding::hub_audience(hub_root_key)?;
        let code = ApprovalCode::from_text(code)?;
        let device = identity::OfferedDevice::from_code(audience, code, offer)?;
        Ok(Self { device })
    }

    /// The last message for the box: it lets the device into `account`, whose
    /// root key is `root_key`. Only after the person was asked and said yes.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not 16
    /// bytes, and the signing errors.
    pub fn approve(&self, root_key: &RootKey, account: &[u8], issued_at: u64) -> Result<Vec<u8>> {
        let account = encoding::account(account)?;
        let at = UnixTime::from_secs(issued_at);
        Ok(self.device.approve(account, root_key.signing_key(), at)?)
    }
}

/// A device that is signed in and shows the code itself, for a computer
/// without a camera.
#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ShownApproval {
    code: ApprovalCode,
    // Goes with the first offer. A lock, not `&mut self`: binding generators
    // hand out shared handles.
    waiting: Mutex<Option<identity::ShownApproval>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ShownApproval {
    /// Makes a code that counts for ten minutes from `system_time`, this
    /// device's clock.
    ///
    /// # Errors
    ///
    /// Those of [`NewDevice::show`].
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn show(hub_root_key: &[u8], system_time: u64) -> Result<Self> {
        let audience = encoding::hub_audience(hub_root_key)?;
        let at = UnixTime::from_secs(system_time);
        let waiting = identity::ShownApproval::new(audience, random_bytes()?, random_bytes()?, at);
        Ok(Self {
            code: waiting.code().clone(),
            waiting: Mutex::new(Some(waiting)),
        })
    }

    /// The text of the code. Whoever reads it can take part in the approval,
    /// so it goes nowhere but on the screen.
    pub fn code(&self) -> String {
        self.code.to_text().to_string()
    }

    /// The name of the box, 64 lowercase hex digits.
    pub fn box_name(&self) -> String {
        hex(&self.code.box_name())
    }

    /// Takes the first message in the box, once: with a second offer to choose
    /// from, whoever photographed the code could look for one with the digits
    /// of the first.
    ///
    /// # Errors
    ///
    /// [`Expired`](ErrorCode::Expired) once ten minutes passed, if the clock
    /// went back, or for a second call, also after one that failed; and
    /// [`BadSignature`](ErrorCode::BadSignature) or
    /// [`Malformed`](ErrorCode::Malformed) for something else than an offer
    /// with this code. Each needs a new code.
    pub fn take_offer(&self, offer: &[u8], system_time: u64) -> Result<UnconfirmedDevice> {
        // Nothing panics while holding the lock.
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let waiting = waiting.take().ok_or(ErrorCode::Expired)?;
        let taken = waiting.take_offer(offer, UnixTime::from_secs(system_time))?;
        Ok(UnconfirmedDevice { taken })
    }
}

/// The one device that answered to a [`ShownApproval`]. It may be that of
/// somebody who photographed the code.
#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct UnconfirmedDevice {
    taken: identity::UnconfirmedOffer,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl UnconfirmedDevice {
    /// The second message for the box. The new device shows its six digits
    /// once it has this.
    pub fn nonce(&self) -> Vec<u8> {
        self.taken.nonce().to_vec()
    }

    /// The device before the person, for the six digits that they read on it.
    ///
    /// # Errors
    ///
    /// [`HashMismatch`](ErrorCode::HashMismatch) for other digits: the person
    /// mistyped, or another device answered.
    pub fn confirm(&self, digits: &str) -> Result<OfferedDevice> {
        let device = self.taken.confirm(digits)?.clone();
        Ok(OfferedDevice { device })
    }
}
