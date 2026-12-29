//! The way back by mail for JavaScript: see `crate::recovery`.

use std::sync::Arc;

use js_sys::Uint8Array;
use wasm_bindgen::prelude::wasm_bindgen;
use zeroize::{Zeroize as _, Zeroizing};

use super::openers::all;
use super::{JsResult, RootKey, ViewerState, number, time, wrap};

/// What the root key of an account says of its mail address.
#[wasm_bindgen]
pub struct RecoveryConsent(crate::RecoveryConsent);

#[wasm_bindgen]
impl RecoveryConsent {
    /// Of an account that never signed one.
    pub fn none(account: &[u8], hub_root_key: &[u8]) -> JsResult<RecoveryConsent> {
        wrap(crate::RecoveryConsent::none(account, hub_root_key)).map(Self)
    }

    /// Whether the account has an address.
    #[wasm_bindgen(js_name = hasAddress)]
    pub fn has_address(&self) -> bool {
        self.0.has_address()
    }

    /// Whether the way back is open.
    #[wasm_bindgen(js_name = wayBack)]
    pub fn way_back(&self) -> bool {
        self.0.way_back()
    }

    /// Whether it is about `address`.
    #[wasm_bindgen(js_name = isFor)]
    pub fn is_for(&self, address: String, salt: Vec<u8>) -> bool {
        let (address, salt) = (Zeroizing::new(address), Zeroizing::new(salt));
        self.0.is_for(&address, &salt)
    }

    /// The envelope.
    pub fn envelope(&self) -> Option<Vec<u8>> {
        self.0.envelope()
    }
}

/// A new consent.
#[wasm_bindgen]
pub struct NewRecoveryConsent(crate::NewRecoveryConsent);

#[wasm_bindgen]
impl NewRecoveryConsent {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The salt, for the hub.
    #[wasm_bindgen(getter)]
    pub fn salt(&self) -> Option<Uint8Array> {
        self.0.salt.as_deref().map(Uint8Array::from)
    }
}

impl Drop for NewRecoveryConsent {
    fn drop(&mut self) {
        self.0.salt.zeroize();
    }
}

/// The way back of a person that this device has not taken yet.
#[wasm_bindgen]
pub struct Recovery(Arc<crate::Recovery>);

#[wasm_bindgen]
impl Recovery {
    /// The root key that took over.
    #[wasm_bindgen(js_name = rootKey)]
    pub fn root_key(&self) -> Vec<u8> {
        self.0.root_key()
    }

    /// When it took over.
    #[wasm_bindgen(js_name = recoveredAt)]
    pub fn recovered_at(&self) -> JsResult<f64> {
        number(self.0.recovered_at())
    }
}

#[wasm_bindgen]
impl RootKey {
    /// Signs which address the account has, after `before`.
    #[wasm_bindgen(js_name = signRecoveryConsent)]
    pub fn sign_recovery_consent(
        &self,
        before: &RecoveryConsent,
        address: Option<String>,
        way_back: bool,
        signed_at: f64,
    ) -> JsResult<NewRecoveryConsent> {
        let at = time(signed_at)?;
        let signed = self
            .0
            .sign_recovery_consent(&before.0, address, way_back, at);
        wrap(signed).map(NewRecoveryConsent)
    }

    /// Signs that this root key takes over with the consent of the lost one.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes lists by value"
    )]
    #[expect(clippy::too_many_arguments, reason = "the fields of a recovery")]
    pub fn recover(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        old_root_key: &[u8],
        previous_change: Option<Vec<u8>>,
        end: Vec<Uint8Array>,
        consent: &[u8],
        signed_at: f64,
    ) -> JsResult<Vec<u8>> {
        let (end, at) = (all(&end), time(signed_at)?);
        wrap(self.0.recover(
            account,
            hub_root_key,
            old_root_key,
            previous_change,
            end,
            consent,
            at,
        ))
    }
}

#[wasm_bindgen]
impl ViewerState {
    /// The way back of `account` in what the hub served. Pins nothing.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes lists by value"
    )]
    pub fn recovery(
        &self,
        account: &[u8],
        envelope: &[u8],
        changes: Vec<Uint8Array>,
        system_time: f64,
    ) -> JsResult<Option<Recovery>> {
        let now = time(system_time)?;
        let found = wrap(self.0.recovery(account, envelope, all(&changes), now))?;
        Ok(found.map(Recovery))
    }

    /// Pins the root key of `recovery`, after the person was told.
    #[wasm_bindgen(js_name = takeRecovery)]
    pub fn take_recovery(&self, recovery: &Recovery, system_time: f64) -> JsResult<f64> {
        let now = time(system_time)?;
        number(wrap(self.0.take_recovery(&recovery.0, now))?)
    }

    /// When the last way back in the pin was signed.
    #[wasm_bindgen(js_name = recoveredAt)]
    pub fn recovered_at(&self, account: &[u8]) -> JsResult<Option<f64>> {
        wrap(self.0.recovered_at(account))?.map(number).transpose()
    }

    /// Verifies what the root key says of the account's address.
    #[wasm_bindgen(js_name = verifyRecoveryConsent)]
    pub fn verify_recovery_consent(
        &self,
        account: &[u8],
        envelope: &[u8],
        newest: Option<Vec<u8>>,
        system_time: f64,
    ) -> JsResult<RecoveryConsent> {
        let now = time(system_time)?;
        wrap(
            self.0
                .verify_recovery_consent(account, envelope, newest, now),
        )
        .map(RecoveryConsent)
    }
}
