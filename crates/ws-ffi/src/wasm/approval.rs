//! The approval of a new device for JavaScript: see `crate::approval`.

use wasm_bindgen::prelude::wasm_bindgen;

use super::{JsResult, RootKey, Session, time, wrap};

/// What a scanned code says.
#[wasm_bindgen]
pub struct ScannedCode(crate::ScannedCode);

#[wasm_bindgen]
impl ScannedCode {
    /// The name of the box.
    #[wasm_bindgen(getter, js_name = boxName)]
    pub fn box_name(&self) -> String {
        self.0.box_name.clone()
    }

    /// Whether a new device shows the code.
    #[wasm_bindgen(getter, js_name = shownByNewDevice)]
    pub fn shown_by_new_device(&self) -> bool {
        self.0.shown_by_new_device
    }
}

/// Reads the text of an approval code.
#[wasm_bindgen(js_name = readApprovalCode)]
pub fn read_approval_code(text: &str) -> JsResult<ScannedCode> {
    wrap(crate::read_approval_code(text)).map(ScannedCode)
}

/// The modules of the QR code for an approval code.
#[wasm_bindgen(js_name = drawCode)]
pub fn draw_code(text: &str) -> JsResult<Vec<u8>> {
    wrap(crate::draw_code(text))
}

/// The text of a QR code in a picture.
#[wasm_bindgen(js_name = readCode)]
pub fn read_code(luma: &[u8], width: u32, height: u32) -> Option<String> {
    crate::read_code(luma, width, height)
}

/// A device that wants in.
#[wasm_bindgen]
pub struct NewDevice(crate::NewDevice);

#[wasm_bindgen]
impl NewDevice {
    /// A new device that shows the code itself.
    pub fn show(hub_root_key: &[u8]) -> JsResult<NewDevice> {
        wrap(crate::NewDevice::show(hub_root_key)).map(Self)
    }

    /// A new device that scanned the code of one that is signed in.
    pub fn scan(code: &str, hub_root_key: &[u8]) -> JsResult<NewDevice> {
        wrap(crate::NewDevice::scan(code, hub_root_key)).map(Self)
    }

    /// The text of the code.
    pub fn code(&self) -> String {
        self.0.code()
    }

    /// The name of the box.
    #[wasm_bindgen(js_name = boxName)]
    pub fn box_name(&self) -> String {
        self.0.box_name()
    }

    /// The first message for the box.
    pub fn offer(&self) -> Vec<u8> {
        self.0.offer()
    }

    /// The six digits.
    pub fn digits(&self, nonce: &[u8]) -> JsResult<String> {
        wrap(self.0.digits(nonce))
    }

    /// Opens the last message in the box.
    #[wasm_bindgen(js_name = openAnswer)]
    pub fn open_answer(&self, answer: &[u8], system_time: f64) -> JsResult<ApprovedDevice> {
        wrap(self.0.open_answer(answer, time(system_time)?)).map(ApprovedDevice)
    }
}

/// A new device that somebody let in.
#[wasm_bindgen]
pub struct ApprovedDevice(crate::ApprovedDevice);

#[wasm_bindgen]
impl ApprovedDevice {
    /// The account id.
    pub fn account(&self) -> Vec<u8> {
        self.0.account()
    }

    /// The encoded root key.
    #[wasm_bindgen(js_name = rootKey)]
    pub fn root_key(&self) -> Vec<u8> {
        self.0.root_key()
    }

    /// The certificate of the device key.
    pub fn certificate(&self) -> Vec<u8> {
        self.0.certificate()
    }

    /// The session of the device.
    pub fn session(&self) -> Session {
        Session(self.0.session())
    }
}

/// The new device that stands before the person.
#[wasm_bindgen]
pub struct OfferedDevice(crate::OfferedDevice);

#[wasm_bindgen]
impl OfferedDevice {
    /// The device that shows `code`.
    #[wasm_bindgen(js_name = fromCode)]
    pub fn from_code(code: &str, offer: &[u8], hub_root_key: &[u8]) -> JsResult<OfferedDevice> {
        wrap(crate::OfferedDevice::from_code(code, offer, hub_root_key)).map(Self)
    }

    /// The last message for the box.
    pub fn approve(&self, root_key: &RootKey, account: &[u8], issued_at: f64) -> JsResult<Vec<u8>> {
        wrap(self.0.approve(&root_key.0, account, time(issued_at)?))
    }
}

/// A device that is signed in and shows the code itself.
#[wasm_bindgen]
pub struct ShownApproval(crate::ShownApproval);

#[wasm_bindgen]
impl ShownApproval {
    /// Makes a code.
    pub fn show(hub_root_key: &[u8], system_time: f64) -> JsResult<ShownApproval> {
        wrap(crate::ShownApproval::show(hub_root_key, time(system_time)?)).map(Self)
    }

    /// The text of the code.
    pub fn code(&self) -> String {
        self.0.code()
    }

    /// The name of the box.
    #[wasm_bindgen(js_name = boxName)]
    pub fn box_name(&self) -> String {
        self.0.box_name()
    }

    /// Takes the first message in the box, once.
    #[wasm_bindgen(js_name = takeOffer)]
    pub fn take_offer(&self, offer: &[u8], system_time: f64) -> JsResult<UnconfirmedDevice> {
        wrap(self.0.take_offer(offer, time(system_time)?)).map(UnconfirmedDevice)
    }
}

/// The one device that answered to a shown code.
#[wasm_bindgen]
pub struct UnconfirmedDevice(crate::UnconfirmedDevice);

#[wasm_bindgen]
impl UnconfirmedDevice {
    /// The second message for the box.
    pub fn nonce(&self) -> Vec<u8> {
        self.0.nonce()
    }

    /// The device before the person.
    pub fn confirm(&self, digits: &str) -> JsResult<OfferedDevice> {
        wrap(self.0.confirm(digits)).map(OfferedDevice)
    }
}
