//! Openers for JavaScript: see `crate::opener`.

use js_sys::Uint8Array;
use wasm_bindgen::prelude::wasm_bindgen;

use super::{JsResult, RootKey, Session, ViewerState, time, wrap};

/// What the holder of a passkey or a key file has in hand.
#[wasm_bindgen]
pub struct Opener(crate::Opener);

#[wasm_bindgen]
impl Opener {
    /// The opener with these 32 secret bytes.
    #[wasm_bindgen(js_name = fromSecret)]
    pub fn from_secret(secret: Vec<u8>) -> JsResult<Opener> {
        wrap(crate::Opener::from_secret(secret)).map(Self)
    }

    /// The hash of the public key.
    pub fn id(&self) -> Vec<u8> {
        self.0.id()
    }

    /// The entry of this opener for the list of `account`.
    pub fn entry(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        root_key: &[u8],
        credential_id: Option<Vec<u8>>,
        name: &str,
        made_at: f64,
    ) -> JsResult<OpenerEntry> {
        let at = time(made_at)?;
        let entry = self
            .0
            .entry(account, hub_root_key, root_key, credential_id, name, at);
        wrap(entry).map(OpenerEntry)
    }

    /// Opens the copy of the root secret on a device that knows the account.
    #[wasm_bindgen(js_name = openShare)]
    pub fn open_share(&self, account: &[u8], root_key: &[u8], share: &[u8]) -> JsResult<RootKey> {
        wrap(self.0.open_share(account, root_key, share)).map(RootKey)
    }
}

/// An opener as the person reads it in the list.
#[wasm_bindgen]
pub struct OpenerInfo(crate::OpenerInfo);

#[wasm_bindgen]
impl OpenerInfo {
    /// The hash of the public key.
    #[wasm_bindgen(getter)]
    pub fn id(&self) -> Vec<u8> {
        self.0.id.clone()
    }

    /// The credential id of a passkey.
    #[wasm_bindgen(getter, js_name = credentialId)]
    pub fn credential_id(&self) -> Option<Vec<u8>> {
        self.0.credential_id.clone()
    }

    /// The name.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.0.name.clone()
    }

    /// The day on which it was made, in days since 1970.
    #[wasm_bindgen(getter, js_name = madeOn)]
    pub fn made_on(&self) -> u32 {
        self.0.made_on
    }
}

/// An opener that is to come into the list.
#[wasm_bindgen]
pub struct OpenerEntry(crate::OpenerEntry);

#[wasm_bindgen]
impl OpenerEntry {
    /// What the person reads of it.
    pub fn info(&self) -> OpenerInfo {
        OpenerInfo(self.0.info())
    }
}

/// The verified list of an account's openers, or that it has none yet.
#[wasm_bindgen]
pub struct OpenerList(crate::OpenerList);

#[wasm_bindgen]
impl OpenerList {
    /// The list of an account that has none yet.
    pub fn none(account: &[u8], hub_root_key: &[u8]) -> JsResult<OpenerList> {
        wrap(crate::OpenerList::none(account, hub_root_key)).map(Self)
    }

    /// The openers.
    pub fn openers(&self) -> Vec<OpenerInfo> {
        self.0.openers().into_iter().map(OpenerInfo).collect()
    }

    /// The envelope.
    pub fn envelope(&self) -> Option<Vec<u8>> {
        self.0.envelope()
    }
}

/// The copy of the root secret for one opener.
#[wasm_bindgen]
pub struct SealedToOpener(crate::SealedToOpener);

#[wasm_bindgen]
impl SealedToOpener {
    /// The hash of the opener's public key.
    #[wasm_bindgen(getter)]
    pub fn id(&self) -> Vec<u8> {
        self.0.id.clone()
    }

    /// The copy.
    #[wasm_bindgen(getter)]
    pub fn share(&self) -> Vec<u8> {
        self.0.share.clone()
    }
}

/// A new list, with the copies that the hub does not have yet.
#[wasm_bindgen]
pub struct SignedOpenerList(crate::SignedOpenerList);

#[wasm_bindgen]
impl SignedOpenerList {
    /// The envelope of the list.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The copies.
    #[wasm_bindgen(getter)]
    pub fn shares(&self) -> Vec<SealedToOpener> {
        self.0.shares.iter().cloned().map(SealedToOpener).collect()
    }
}

/// An account that an opener opened.
#[wasm_bindgen]
pub struct OpenedAccount(crate::OpenedAccount);

#[wasm_bindgen]
impl OpenedAccount {
    /// The account id.
    pub fn account(&self) -> Vec<u8> {
        self.0.account()
    }

    /// The root key.
    #[wasm_bindgen(js_name = rootKey)]
    pub fn root_key(&self) -> RootKey {
        RootKey(self.0.root_key())
    }

    /// The openers of the account.
    pub fn openers(&self) -> OpenerList {
        OpenerList(self.0.openers())
    }
}

/// The byte strings of a list from JavaScript.
pub(super) fn all(list: &[Uint8Array]) -> Vec<Vec<u8>> {
    list.iter().map(Uint8Array::to_vec).collect()
}

#[wasm_bindgen]
impl RootKey {
    /// Signs the list that follows `before`, with the openers that `keep`
    /// names.
    #[wasm_bindgen(js_name = signOpeners)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes lists by value"
    )]
    pub fn sign_openers(
        &self,
        before: &OpenerList,
        keep: Vec<Uint8Array>,
        signed_at: f64,
    ) -> JsResult<SignedOpenerList> {
        let at = time(signed_at)?;
        wrap(self.0.sign_openers(&before.0, all(&keep), at)).map(SignedOpenerList)
    }

    /// As `signOpeners`, and adds `opener`.
    #[wasm_bindgen(js_name = signOpenersWith)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes lists by value"
    )]
    pub fn sign_openers_with(
        &self,
        before: &OpenerList,
        keep: Vec<Uint8Array>,
        opener: &OpenerEntry,
        signed_at: f64,
    ) -> JsResult<SignedOpenerList> {
        let at = time(signed_at)?;
        let signed = self
            .0
            .sign_openers_with(&before.0, all(&keep), &opener.0, at);
        wrap(signed).map(SignedOpenerList)
    }
}

#[wasm_bindgen]
impl Session {
    /// Asks the other devices of the account to add `opener`.
    #[wasm_bindgen(js_name = requestOpener)]
    pub fn request_opener(&self, opener: &OpenerEntry, signed_at: f64) -> JsResult<Vec<u8>> {
        wrap(self.0.request_opener(&opener.0, time(signed_at)?))
    }
}

#[wasm_bindgen]
impl ViewerState {
    /// Signs in with `opener` on a device that knows nothing of the account.
    #[wasm_bindgen(js_name = signIn)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes lists by value"
    )]
    pub fn sign_in(
        &self,
        opener: &Opener,
        share: &[u8],
        openers: &[u8],
        statement: &[u8],
        changes: Vec<Uint8Array>,
        system_time: f64,
    ) -> JsResult<OpenedAccount> {
        let now = time(system_time)?;
        let opened = self
            .0
            .sign_in(&opener.0, share, openers, statement, all(&changes), now);
        wrap(opened).map(OpenedAccount)
    }

    /// Verifies the list of the openers of `account`.
    #[wasm_bindgen(js_name = verifyOpeners)]
    pub fn verify_openers(
        &self,
        account: &[u8],
        envelope: &[u8],
        newest: Option<Vec<u8>>,
        system_time: f64,
    ) -> JsResult<OpenerList> {
        let now = time(system_time)?;
        wrap(self.0.verify_openers(account, envelope, newest, now)).map(OpenerList)
    }

    /// Verifies that a device of `account` asks for an opener.
    #[wasm_bindgen(js_name = verifyOpenerRequest)]
    pub fn verify_opener_request(
        &self,
        account: &[u8],
        standing: &[u8],
        request: &[u8],
        system_time: f64,
    ) -> JsResult<OpenerEntry> {
        let now = time(system_time)?;
        wrap(
            self.0
                .verify_opener_request(account, standing, request, now),
        )
        .map(OpenerEntry)
    }
}
