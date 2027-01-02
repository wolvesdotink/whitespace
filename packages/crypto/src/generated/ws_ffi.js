/* @ts-self-types="./ws_ffi.d.ts" */

/**
 * A new device that somebody let in.
 */
export class ApprovedDevice {
    static __wrap(ptr) {
        const obj = Object.create(ApprovedDevice.prototype);
        obj.__wbg_ptr = ptr;
        ApprovedDeviceFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ApprovedDeviceFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_approveddevice_free(ptr, 0);
    }
    /**
     * The account id.
     * @returns {Uint8Array}
     */
    account() {
        const ret = wasm.approveddevice_account(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The certificate of the device key.
     * @returns {Uint8Array}
     */
    certificate() {
        const ret = wasm.approveddevice_certificate(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The encoded root key.
     * @returns {Uint8Array}
     */
    rootKey() {
        const ret = wasm.approveddevice_rootKey(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The session of the device.
     * @returns {Session}
     */
    session() {
        const ret = wasm.approveddevice_session(this.__wbg_ptr);
        return Session.__wrap(ret);
    }
}
if (Symbol.dispose) ApprovedDevice.prototype[Symbol.dispose] = ApprovedDevice.prototype.free;

/**
 * The backup keys that somebody with the root key has in hand.
 */
export class BackupKeys {
    static __wrap(ptr) {
        const obj = Object.create(BackupKeys.prototype);
        obj.__wbg_ptr = ptr;
        BackupKeysFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        BackupKeysFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_backupkeys_free(ptr, 0);
    }
    /**
     * Opens the index of a backup.
     * @param {Uint8Array | number[]} sealed
     * @param {Uint8Array | number[]} device_key
     * @param {number} now
     * @returns {Uint8Array}
     */
    open(sealed, device_key, now) {
        const val3 = +now;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(sealed, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.backupkeys_open(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v4 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v4;
    }
    /**
     * Seals the index of a backup to another key.
     * @param {Uint8Array | number[]} sealed
     * @param {Uint8Array | number[]} device_key
     * @param {number} now
     * @param {Uint8Array | number[]} backup_key
     * @returns {Uint8Array}
     */
    reseal(sealed, device_key, now, backup_key) {
        const val4 = +now;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(sealed, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(backup_key, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.backupkeys_reseal(this.__wbg_ptr, ptr0, len0, ptr1, len1, val4, ptr2, len2);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v5 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v5;
    }
    /**
     * All of them, sealed for the next root key.
     * @param {RootKey} new_root_key
     * @returns {Uint8Array}
     */
    sealFor(new_root_key) {
        _assertClass(new_root_key, RootKey);
        const ret = wasm.backupkeys_sealFor(this.__wbg_ptr, new_root_key.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) BackupKeys.prototype[Symbol.dispose] = BackupKeys.prototype.free;

/**
 * A clean copy.
 */
export class CleanFile {
    static __wrap(ptr) {
        const obj = Object.create(CleanFile.prototype);
        obj.__wbg_ptr = ptr;
        CleanFileFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        CleanFileFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_cleanfile_free(ptr, 0);
    }
    /**
     * The content id of the copy in hex.
     * @returns {string}
     */
    get contentIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.cleanfile_contentIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * How long it plays, in milliseconds.
     * @returns {number}
     */
    get durationMillis() {
        const ret = wasm.cleanfile_durationMillis(this.__wbg_ptr);
        return ret;
    }
    /**
     * Its size in bytes.
     * @returns {number}
     */
    get size() {
        const ret = wasm.cleanfile_size(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) CleanFile.prototype[Symbol.dispose] = CleanFile.prototype.free;

/**
 * The clean copy of a video.
 */
export class CleanVideo {
    static __wrap(ptr) {
        const obj = Object.create(CleanVideo.prototype);
        obj.__wbg_ptr = ptr;
        CleanVideoFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        CleanVideoFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_cleanvideo_free(ptr, 0);
    }
    /**
     * The file.
     * @returns {CleanFile}
     */
    get file() {
        const ret = wasm.cleanvideo_file(this.__wbg_ptr);
        return CleanFile.__wrap(ret);
    }
    /**
     * Whether it has sound.
     * @returns {boolean}
     */
    get hasSound() {
        const ret = wasm.cleanvideo_hasSound(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The height of the picture after its rotation.
     * @returns {number}
     */
    get height() {
        const ret = wasm.cleanvideo_height(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Whether it holds pictures from before the start a trim gave it.
     * @returns {boolean}
     */
    get hiddenStart() {
        const ret = wasm.cleanvideo_hiddenStart(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The width of the picture after its rotation.
     * @returns {number}
     */
    get width() {
        const ret = wasm.cleanvideo_width(this.__wbg_ptr);
        return ret >>> 0;
    }
}
if (Symbol.dispose) CleanVideo.prototype[Symbol.dispose] = CleanVideo.prototype.free;

/**
 * One version of the terms of a collaboration.
 */
export class CollaborationTerms {
    static __wrap(ptr) {
        const obj = Object.create(CollaborationTerms.prototype);
        obj.__wbg_ptr = ptr;
        CollaborationTermsFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        CollaborationTermsFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_collaborationterms_free(ptr, 0);
    }
    /**
     * What else they agree on.
     * @returns {string}
     */
    get agreed() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.collaborationterms_agreed(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * In how many days the other side answers a draft.
     * @returns {number}
     */
    get answerDays() {
        const ret = wasm.collaborationterms_answerDays(this.__wbg_ptr);
        return ret;
    }
    /**
     * How often it may ask for changes.
     * @returns {number}
     */
    get changeRounds() {
        const ret = wasm.collaborationterms_changeRounds(this.__wbg_ptr);
        return ret;
    }
    /**
     * The commission in hundredths of a percent, there with `payer`.
     * @returns {number | undefined}
     */
    get commissionRate() {
        const ret = wasm.collaborationterms_commissionRate(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * The account id of the first side in hex.
     * @returns {string}
     */
    get firstText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.collaborationterms_firstText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The last day on which a month of a partnership begins, if it has one.
     * @returns {number | undefined}
     */
    get lastStart() {
        const ret = wasm.collaborationterms_lastStart(this.__wbg_ptr);
        return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
    }
    /**
     * What each month of a partnership costs in euro cents.
     * @returns {number | undefined}
     */
    get monthlyFee() {
        const ret = wasm.collaborationterms_monthlyFee(this.__wbg_ptr);
        return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
    }
    /**
     * The number of this version.
     * @returns {number}
     */
    get number() {
        const ret = wasm.collaborationterms_number(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * The side that owns the project, 1 or 2.
     * @returns {number}
     */
    get owner() {
        const ret = wasm.collaborationterms_owner(this.__wbg_ptr);
        return ret;
    }
    /**
     * The parts, in order.
     * @returns {TermsPart[]}
     */
    get parts() {
        const ret = wasm.collaborationterms_parts(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The side that pays for the parts with a price, 1 or 2, if one has one,
     * or for each month of a partnership.
     * @returns {number | undefined}
     */
    get payer() {
        const ret = wasm.collaborationterms_payer(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * How many days a part that is a post stays public at least, from its
     * publication. It says nothing about a story.
     * @returns {number}
     */
    get publicDays() {
        const ret = wasm.collaborationterms_publicDays(this.__wbg_ptr);
        return ret;
    }
    /**
     * The id of the request in hex.
     * @returns {string}
     */
    get requestText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.collaborationterms_requestText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The account id of the second side in hex.
     * @returns {string}
     */
    get secondText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.collaborationterms_secondText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Whether the side that delivers a part shares its figures.
     * @returns {boolean}
     */
    get sharesFigures() {
        const ret = wasm.collaborationterms_sharesFigures(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The terms id in hex.
     * @returns {string}
     */
    get termsIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.collaborationterms_termsIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The title.
     * @returns {string}
     */
    get title() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.collaborationterms_title(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) CollaborationTerms.prototype[Symbol.dispose] = CollaborationTerms.prototype.free;

/**
 * An object a player may load.
 */
export class DerivedObject {
    static __wrap(ptr) {
        const obj = Object.create(DerivedObject.prototype);
        obj.__wbg_ptr = ptr;
        DerivedObjectFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        DerivedObjectFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_derivedobject_free(ptr, 0);
    }
    /**
     * The content id in hex.
     * @returns {string}
     */
    get contentId() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.derivedobject_contentId(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The provider ids, in hex.
     * @returns {string[]}
     */
    get locations() {
        const ret = wasm.derivedobject_locations(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Whether it is a playlist, and no segment.
     * @returns {boolean}
     */
    get playlist() {
        const ret = wasm.derivedobject_playlist(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The size in bytes.
     * @returns {number}
     */
    get size() {
        const ret = wasm.derivedobject_size(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) DerivedObject.prototype[Symbol.dispose] = DerivedObject.prototype.free;

/**
 * Why a draft cannot be published.
 */
export class DraftFault {
    static __wrap(ptr) {
        const obj = Object.create(DraftFault.prototype);
        obj.__wbg_ptr = ptr;
        DraftFaultFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        DraftFaultFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_draftfault_free(ptr, 0);
    }
    /**
     * The index of the block at fault, if one is.
     * @returns {number | undefined}
     */
    get block() {
        const ret = wasm.draftfault_block(this.__wbg_ptr);
        return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
    }
    /**
     * The error code.
     * @returns {string}
     */
    get code() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.draftfault_code(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) DraftFault.prototype[Symbol.dispose] = DraftFault.prototype.free;

/**
 * The key pair of one account export.
 */
export class ExportRequest {
    static __wrap(ptr) {
        const obj = Object.create(ExportRequest.prototype);
        obj.__wbg_ptr = ptr;
        ExportRequestFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ExportRequestFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_exportrequest_free(ptr, 0);
    }
    /**
     * The body of `POST /identity/accounts/{account}/export`.
     * @returns {string}
     */
    body() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.exportrequest_body(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * A new key pair for the export of `account` from the hub
     * `hub_root_key`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {ExportRequest}
     */
    static generate(account, hub_root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.exportrequest_generate(ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ExportRequest.__wrap(ret[0]);
    }
    /**
     * Opens the hub's whole answer once and returns the bundle.
     *
     * The answer arrives as an owned buffer, which is wiped before the
     * call returns. The bundle goes out as a new JavaScript array, and
     * its Rust buffer is wiped: a `Vec<u8>` returned through the glue
     * would be freed without that.
     * @param {string} signature
     * @param {Uint8Array | number[]} sealed
     * @param {number} verification_time
     * @returns {Uint8Array}
     */
    open(signature, sealed, verification_time) {
        const val3 = +verification_time;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(signature, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(sealed, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.exportrequest_open(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
}
if (Symbol.dispose) ExportRequest.prototype[Symbol.dispose] = ExportRequest.prototype.free;

/**
 * The backup key of an account.
 */
export class HeldBackupKey {
    static __wrap(ptr) {
        const obj = Object.create(HeldBackupKey.prototype);
        obj.__wbg_ptr = ptr;
        HeldBackupKeyFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        HeldBackupKeyFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_heldbackupkey_free(ptr, 0);
    }
    /**
     * The encoded key.
     * @returns {Uint8Array}
     */
    get key() {
        const ret = wasm.heldbackupkey_key(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The number of its statement.
     * @returns {number}
     */
    get number() {
        const ret = wasm.heldbackupkey_number(this.__wbg_ptr);
        return ret >>> 0;
    }
}
if (Symbol.dispose) HeldBackupKey.prototype[Symbol.dispose] = HeldBackupKey.prototype.free;

/**
 * A smaller version of an image.
 */
export class ImageVersion {
    static __wrap(ptr) {
        const obj = Object.create(ImageVersion.prototype);
        obj.__wbg_ptr = ptr;
        ImageVersionFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ImageVersionFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_imageversion_free(ptr, 0);
    }
    /**
     * The content id in hex.
     * @returns {string}
     */
    get contentId() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.imageversion_contentId(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The height in pixels.
     * @returns {number}
     */
    get height() {
        const ret = wasm.imageversion_height(this.__wbg_ptr);
        return ret;
    }
    /**
     * The provider ids, in hex.
     * @returns {string[]}
     */
    get locations() {
        const ret = wasm.imageversion_locations(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The media type code.
     * @returns {number}
     */
    get mediaType() {
        const ret = wasm.imageversion_mediaType(this.__wbg_ptr);
        return ret;
    }
    /**
     * The content id of the original in hex.
     * @returns {string}
     */
    get original() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.imageversion_original(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The size in bytes.
     * @returns {number}
     */
    get size() {
        const ret = wasm.imageversion_size(this.__wbg_ptr);
        return ret;
    }
    /**
     * The width in pixels.
     * @returns {number}
     */
    get width() {
        const ret = wasm.imageversion_width(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) ImageVersion.prototype[Symbol.dispose] = ImageVersion.prototype.free;

/**
 * The keys of the messenger. They stay in the memory of this module until
 * `free` wipes them.
 */
export class MessengerKeys {
    static __wrap(ptr) {
        const obj = Object.create(MessengerKeys.prototype);
        obj.__wbg_ptr = ptr;
        MessengerKeysFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        MessengerKeysFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_messengerkeys_free(ptr, 0);
    }
    /**
     * A view of the keys, not a copy: the other module copies them from here
     * straight into its own memory. It is good until the next call into this
     * module.
     * @returns {Uint8Array}
     */
    view() {
        const ret = wasm.messengerkeys_view(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) MessengerKeys.prototype[Symbol.dispose] = MessengerKeys.prototype.free;

/**
 * A device that wants in.
 */
export class NewDevice {
    static __wrap(ptr) {
        const obj = Object.create(NewDevice.prototype);
        obj.__wbg_ptr = ptr;
        NewDeviceFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        NewDeviceFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_newdevice_free(ptr, 0);
    }
    /**
     * The name of the box.
     * @returns {string}
     */
    boxName() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.newdevice_boxName(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The text of the code.
     * @returns {string}
     */
    code() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.newdevice_code(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The six digits.
     * @param {Uint8Array | number[]} nonce
     * @returns {string}
     */
    digits(nonce) {
        let deferred3_0;
        let deferred3_1;
        try {
            const ptr0 = passArray8ToWasm0(nonce, wasm.__wbindgen_malloc);
            const len0 = WASM_VECTOR_LEN;
            const ret = wasm.newdevice_digits(this.__wbg_ptr, ptr0, len0);
            var ptr2 = ret[0];
            var len2 = ret[1];
            if (ret[3]) {
                ptr2 = 0; len2 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred3_0 = ptr2;
            deferred3_1 = len2;
            return getStringFromWasm0(ptr2, len2);
        } finally {
            wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
        }
    }
    /**
     * The first message for the box.
     * @returns {Uint8Array}
     */
    offer() {
        const ret = wasm.newdevice_offer(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * Opens the last message in the box.
     * @param {Uint8Array | number[]} answer
     * @param {number} system_time
     * @returns {ApprovedDevice}
     */
    openAnswer(answer, system_time) {
        const val2 = +system_time;
        const ptr0 = passArray8ToWasm0(answer, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.newdevice_openAnswer(this.__wbg_ptr, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ApprovedDevice.__wrap(ret[0]);
    }
    /**
     * A new device that scanned the code of one that is signed in.
     * @param {string} code
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {NewDevice}
     */
    static scan(code, hub_root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(code, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.newdevice_scan(ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return NewDevice.__wrap(ret[0]);
    }
    /**
     * A new device that shows the code itself.
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {NewDevice}
     */
    static show(hub_root_key) {
        const ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.newdevice_show(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return NewDevice.__wrap(ret[0]);
    }
}
if (Symbol.dispose) NewDevice.prototype[Symbol.dispose] = NewDevice.prototype.free;

/**
 * A new consent.
 */
export class NewRecoveryConsent {
    static __wrap(ptr) {
        const obj = Object.create(NewRecoveryConsent.prototype);
        obj.__wbg_ptr = ptr;
        NewRecoveryConsentFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        NewRecoveryConsentFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_newrecoveryconsent_free(ptr, 0);
    }
    /**
     * The envelope.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.newrecoveryconsent_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The salt, for the hub.
     * @returns {Uint8Array | undefined}
     */
    get salt() {
        const ret = wasm.newrecoveryconsent_salt(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) NewRecoveryConsent.prototype[Symbol.dispose] = NewRecoveryConsent.prototype.free;

/**
 * Checks downloaded bytes against a content id and size.
 */
export class ObjectCheck {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ObjectCheckFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_objectcheck_free(ptr, 0);
    }
    /**
     * Checks the size and hash of everything fed.
     */
    finish() {
        const ret = wasm.objectcheck_finish(this.__wbg_ptr);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * A check for the object `content_id` of `size` bytes.
     * @param {Uint8Array | number[]} content_id
     * @param {number} size
     */
    constructor(content_id, size) {
        const val2 = +size;
        const ptr0 = passArray8ToWasm0(content_id, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.objectcheck_new(ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        ObjectCheckFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Bytes accepted so far.
     * @returns {number}
     */
    get received() {
        const ret = wasm.objectcheck_received(this.__wbg_ptr);
        return ret;
    }
    /**
     * Adds the next piece.
     * @param {Uint8Array | number[]} data
     */
    update(data) {
        const ptr0 = passArray8ToWasm0(data, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.objectcheck_update(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
}
if (Symbol.dispose) ObjectCheck.prototype[Symbol.dispose] = ObjectCheck.prototype.free;

/**
 * The new device that stands before the person.
 */
export class OfferedDevice {
    static __wrap(ptr) {
        const obj = Object.create(OfferedDevice.prototype);
        obj.__wbg_ptr = ptr;
        OfferedDeviceFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OfferedDeviceFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_offereddevice_free(ptr, 0);
    }
    /**
     * The last message for the box.
     * @param {RootKey} root_key
     * @param {Uint8Array | number[]} account
     * @param {number} issued_at
     * @returns {Uint8Array}
     */
    approve(root_key, account, issued_at) {
        _assertClass(root_key, RootKey);
        const val2 = +issued_at;
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.offereddevice_approve(this.__wbg_ptr, root_key.__wbg_ptr, ptr0, len0, val2);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v3 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v3;
    }
    /**
     * The device that shows `code`.
     * @param {string} code
     * @param {Uint8Array | number[]} offer
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {OfferedDevice}
     */
    static fromCode(code, offer, hub_root_key) {
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passStringToWasm0(code, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(offer, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.offereddevice_fromCode(ptr0, len0, ptr1, len1, ptr2, len2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OfferedDevice.__wrap(ret[0]);
    }
}
if (Symbol.dispose) OfferedDevice.prototype[Symbol.dispose] = OfferedDevice.prototype.free;

/**
 * An account that an opener opened.
 */
export class OpenedAccount {
    static __wrap(ptr) {
        const obj = Object.create(OpenedAccount.prototype);
        obj.__wbg_ptr = ptr;
        OpenedAccountFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OpenedAccountFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_openedaccount_free(ptr, 0);
    }
    /**
     * The account id.
     * @returns {Uint8Array}
     */
    account() {
        const ret = wasm.openedaccount_account(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The openers of the account.
     * @returns {OpenerList}
     */
    openers() {
        const ret = wasm.openedaccount_openers(this.__wbg_ptr);
        return OpenerList.__wrap(ret);
    }
    /**
     * The root key.
     * @returns {RootKey}
     */
    rootKey() {
        const ret = wasm.openedaccount_rootKey(this.__wbg_ptr);
        return RootKey.__wrap(ret);
    }
}
if (Symbol.dispose) OpenedAccount.prototype[Symbol.dispose] = OpenedAccount.prototype.free;

/**
 * What the holder of a passkey or a key file has in hand.
 */
export class Opener {
    static __wrap(ptr) {
        const obj = Object.create(Opener.prototype);
        obj.__wbg_ptr = ptr;
        OpenerFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OpenerFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_opener_free(ptr, 0);
    }
    /**
     * The entry of this opener for the list of `account`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @param {Uint8Array | number[]} root_key
     * @param {Uint8Array | number[] | null | undefined} credential_id
     * @param {string} name
     * @param {number} made_at
     * @returns {OpenerEntry}
     */
    entry(account, hub_root_key, root_key, credential_id, name, made_at) {
        const val6 = +made_at;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(root_key, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = isLikeNone(credential_id) ? 0 : passArray8ToWasm0(credential_id, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len4 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.opener_entry(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, val6);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OpenerEntry.__wrap(ret[0]);
    }
    /**
     * The opener with these 32 secret bytes.
     * @param {Uint8Array | number[]} secret
     * @returns {Opener}
     */
    static fromSecret(secret) {
        const ptr0 = passArray8ToWasm0(secret, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.opener_fromSecret(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return Opener.__wrap(ret[0]);
    }
    /**
     * The hash of the public key.
     * @returns {Uint8Array}
     */
    id() {
        const ret = wasm.opener_id(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * Opens the copy of the root secret on a device that knows the account.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} root_key
     * @param {Uint8Array | number[]} share
     * @returns {RootKey}
     */
    openShare(account, root_key, share) {
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(share, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.opener_openShare(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RootKey.__wrap(ret[0]);
    }
}
if (Symbol.dispose) Opener.prototype[Symbol.dispose] = Opener.prototype.free;

/**
 * An opener that is to come into the list.
 */
export class OpenerEntry {
    static __wrap(ptr) {
        const obj = Object.create(OpenerEntry.prototype);
        obj.__wbg_ptr = ptr;
        OpenerEntryFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OpenerEntryFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_openerentry_free(ptr, 0);
    }
    /**
     * What the person reads of it.
     * @returns {OpenerInfo}
     */
    info() {
        const ret = wasm.openerentry_info(this.__wbg_ptr);
        return OpenerInfo.__wrap(ret);
    }
}
if (Symbol.dispose) OpenerEntry.prototype[Symbol.dispose] = OpenerEntry.prototype.free;

/**
 * An opener as the person reads it in the list.
 */
export class OpenerInfo {
    static __wrap(ptr) {
        const obj = Object.create(OpenerInfo.prototype);
        obj.__wbg_ptr = ptr;
        OpenerInfoFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OpenerInfoFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_openerinfo_free(ptr, 0);
    }
    /**
     * The credential id of a passkey.
     * @returns {Uint8Array | undefined}
     */
    get credentialId() {
        const ret = wasm.openerinfo_credentialId(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The hash of the public key.
     * @returns {Uint8Array}
     */
    get id() {
        const ret = wasm.openerinfo_id(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The day on which it was made, in days since 1970.
     * @returns {number}
     */
    get madeOn() {
        const ret = wasm.openerinfo_madeOn(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * The name.
     * @returns {string}
     */
    get name() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.openerinfo_name(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) OpenerInfo.prototype[Symbol.dispose] = OpenerInfo.prototype.free;

/**
 * The verified list of an account's openers, or that it has none yet.
 */
export class OpenerList {
    static __wrap(ptr) {
        const obj = Object.create(OpenerList.prototype);
        obj.__wbg_ptr = ptr;
        OpenerListFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OpenerListFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_openerlist_free(ptr, 0);
    }
    /**
     * The envelope.
     * @returns {Uint8Array | undefined}
     */
    envelope() {
        const ret = wasm.openerlist_envelope(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The list of an account that has none yet.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {OpenerList}
     */
    static none(account, hub_root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.openerlist_none(ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OpenerList.__wrap(ret[0]);
    }
    /**
     * The openers.
     * @returns {OpenerInfo[]}
     */
    openers() {
        const ret = wasm.openerlist_openers(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
}
if (Symbol.dispose) OpenerList.prototype[Symbol.dispose] = OpenerList.prototype.free;

/**
 * The root key or the voice key of an organisation.
 */
export class OrganisationKey {
    static __wrap(ptr) {
        const obj = Object.create(OrganisationKey.prototype);
        obj.__wbg_ptr = ptr;
        OrganisationKeyFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OrganisationKeyFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_organisationkey_free(ptr, 0);
    }
    /**
     * A new root key for `organisation`.
     * @param {Uint8Array | number[]} organisation
     * @returns {OrganisationKey}
     */
    static generateRoot(organisation) {
        const ptr0 = passArray8ToWasm0(organisation, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.organisationkey_generateRoot(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OrganisationKey.__wrap(ret[0]);
    }
    /**
     * A new voice key for `organisation`.
     * @param {Uint8Array | number[]} organisation
     * @returns {OrganisationKey}
     */
    static generateVoice(organisation) {
        const ptr0 = passArray8ToWasm0(organisation, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.organisationkey_generateVoice(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OrganisationKey.__wrap(ret[0]);
    }
    /**
     * The key id.
     * @returns {Uint8Array}
     */
    keyId() {
        const ret = wasm.organisationkey_keyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The root key.
     * @returns {RootKey}
     */
    rootKey() {
        const ret = wasm.organisationkey_rootKey(this.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RootKey.__wrap(ret[0]);
    }
    /**
     * A session of the organisation on the hub of `device`.
     * @param {Session} device
     * @returns {Session}
     */
    session(device) {
        _assertClass(device, Session);
        const ret = wasm.organisationkey_session(this.__wbg_ptr, device.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return Session.__wrap(ret[0]);
    }
    /**
     * The key as a share for the device itself.
     * @param {Session} device
     * @returns {Uint8Array}
     */
    shareWithSelf(device) {
        _assertClass(device, Session);
        const ret = wasm.organisationkey_shareWithSelf(this.__wbg_ptr, device.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The key as a share for one device of `account`.
     * @param {ViewerState} viewer
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} standing
     * @param {Uint8Array | number[]} receiving_key
     * @param {number} system_time
     * @returns {Uint8Array}
     */
    shareWith(viewer, account, standing, receiving_key, system_time) {
        _assertClass(viewer, ViewerState);
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(standing, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(receiving_key, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.organisationkey_shareWith(this.__wbg_ptr, viewer.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v5 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v5;
    }
    /**
     * The encoded verifying key.
     * @returns {Uint8Array}
     */
    verifyingKey() {
        const ret = wasm.organisationkey_verifyingKey(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) OrganisationKey.prototype[Symbol.dispose] = OrganisationKey.prototype.free;

/**
 * Why a text is not a recovery phrase.
 */
export class PhraseFault {
    static __wrap(ptr) {
        const obj = Object.create(PhraseFault.prototype);
        obj.__wbg_ptr = ptr;
        PhraseFaultFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        PhraseFaultFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_phrasefault_free(ptr, 0);
    }
    /**
     * `wrong_word`, `wrong_count` or `wrong_checksum`.
     * @returns {string}
     */
    get kind() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.phrasefault_kind(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Where the first wrong word stands, from 1.
     * @returns {number | undefined}
     */
    get position() {
        const ret = wasm.phrasefault_position(this.__wbg_ptr);
        return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
    }
}
if (Symbol.dispose) PhraseFault.prototype[Symbol.dispose] = PhraseFault.prototype.free;

/**
 * One block of a verified post.
 */
export class PostBlock {
    static __wrap(ptr) {
        const obj = Object.create(PostBlock.prototype);
        obj.__wbg_ptr = ptr;
        PostBlockFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        PostBlockFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_postblock_free(ptr, 0);
    }
    /**
     * The alt text of an image.
     * @returns {string | undefined}
     */
    get altText() {
        const ret = wasm.postblock_altText(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The aspect ratio code of an image.
     * @returns {number | undefined}
     */
    get aspectRatio() {
        const ret = wasm.postblock_aspectRatio(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * How long a video or a recording plays, in milliseconds.
     * @returns {number | undefined}
     */
    get durationMs() {
        const ret = wasm.postblock_durationMs(this.__wbg_ptr);
        return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
    }
    /**
     * The height a video is shown at.
     * @returns {number | undefined}
     */
    get height() {
        const ret = wasm.postblock_height(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * The provider ids of an image's original, in hex.
     * @returns {string[]}
     */
    get imageLocations() {
        const ret = wasm.postblock_imageLocations(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The media type code of an image's original.
     * @returns {number | undefined}
     */
    get imageMediaType() {
        const ret = wasm.postblock_imageMediaType(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * The content id of an image's original.
     * @returns {string | undefined}
     */
    get imageOriginal() {
        const ret = wasm.postblock_imageOriginal(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The size in bytes of an image's original.
     * @returns {number | undefined}
     */
    get imageSize() {
        const ret = wasm.postblock_imageSize(this.__wbg_ptr);
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * `"text"`, `"image"`, `"video"`, `"audio"` or `"unsupported"`.
     * @returns {string}
     */
    get kind() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.postblock_kind(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The content id of the original of a video or a recording.
     * @returns {string | undefined}
     */
    get recordingOriginal() {
        const ret = wasm.postblock_recordingOriginal(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The size in bytes of the original of a video or a recording.
     * @returns {number | undefined}
     */
    get recordingSize() {
        const ret = wasm.postblock_recordingSize(this.__wbg_ptr);
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * The text of a text block.
     * @returns {string | undefined}
     */
    get text() {
        const ret = wasm.postblock_text(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The title of a recording.
     * @returns {string | undefined}
     */
    get title() {
        const ret = wasm.postblock_title(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The block type code.
     * @returns {number}
     */
    get typeCode() {
        const ret = wasm.postblock_typeCode(this.__wbg_ptr);
        return ret;
    }
    /**
     * The width a video is shown at.
     * @returns {number | undefined}
     */
    get width() {
        const ret = wasm.postblock_width(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
}
if (Symbol.dispose) PostBlock.prototype[Symbol.dispose] = PostBlock.prototype.free;

/**
 * What a person means to publish.
 */
export class PostDraft {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        PostDraftFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_postdraft_free(ptr, 0);
    }
    /**
     * Adds an image block.
     * @param {Uint8Array | number[]} content_id
     * @param {number} size
     * @param {number} media_type
     * @param {number} width
     * @param {number} height
     * @param {number} aspect_ratio
     * @param {string} alt_text
     */
    addImage(content_id, size, media_type, width, height, aspect_ratio, alt_text) {
        const val3 = +size;
        const val4 = +media_type;
        const val5 = +width;
        const val6 = +height;
        const val7 = +aspect_ratio;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(content_id, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(alt_text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.postdraft_addImage(this.__wbg_ptr, ptr0, len0, val3, val4, val5, val6, val7, ptr1, len1);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Adds an audio block, whose cover is given by its content id or not
     * at all.
     * @param {Uint8Array | number[]} content_id
     * @param {number} size
     * @param {number} duration_millis
     * @param {string} title
     * @param {Uint8Array | number[] | null | undefined} cover
     * @param {number} cover_size
     * @param {string} cover_alt_text
     */
    addSound(content_id, size, duration_millis, title, cover, cover_size, cover_alt_text) {
        const val5 = +size;
        const val6 = +duration_millis;
        const val7 = +cover_size;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passArray8ToWasm0(content_id, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(title, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(cover) ? 0 : passArray8ToWasm0(cover, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passStringToWasm0(cover_alt_text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.postdraft_addSound(this.__wbg_ptr, ptr0, len0, val5, val6, ptr1, len1, ptr2, len2, val7, ptr3, len3);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Adds a text block.
     * @param {string} text
     */
    addText(text) {
        const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.postdraft_addText(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Adds a video block with its poster.
     * @param {Uint8Array | number[]} content_id
     * @param {number} size
     * @param {number} width
     * @param {number} height
     * @param {number} duration_millis
     * @param {string} alt_text
     * @param {Uint8Array | number[]} poster
     * @param {number} poster_size
     */
    addVideo(content_id, size, width, height, duration_millis, alt_text, poster, poster_size) {
        const val4 = +size;
        const val5 = +width;
        const val6 = +height;
        const val7 = +duration_millis;
        const val8 = +poster_size;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(content_id, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(alt_text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(poster, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.postdraft_addVideo(this.__wbg_ptr, ptr0, len0, val4, val5, val6, val7, ptr1, len1, ptr2, len2, val8);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * An empty draft with the language `language`, and the
     * paid-partnership label if `paid_partnership`.
     * @param {string | null | undefined} language
     * @param {boolean} paid_partnership
     */
    constructor(language, paid_partnership) {
        const val2 = +paid_partnership;
        var ptr0 = isLikeNone(language) ? 0 : passStringToWasm0(language, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.postdraft_new(ptr0, len0, val2);
        this.__wbg_ptr = ret;
        PostDraftFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
}
if (Symbol.dispose) PostDraft.prototype[Symbol.dispose] = PostDraft.prototype.free;

/**
 * The way back of a person that this device has not taken yet.
 */
export class Recovery {
    static __wrap(ptr) {
        const obj = Object.create(Recovery.prototype);
        obj.__wbg_ptr = ptr;
        RecoveryFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        RecoveryFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_recovery_free(ptr, 0);
    }
    /**
     * When it took over.
     * @returns {number}
     */
    recoveredAt() {
        const ret = wasm.recovery_recoveredAt(this.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The root key that took over.
     * @returns {Uint8Array}
     */
    rootKey() {
        const ret = wasm.recovery_rootKey(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) Recovery.prototype[Symbol.dispose] = Recovery.prototype.free;

/**
 * What the root key of an account says of its mail address.
 */
export class RecoveryConsent {
    static __wrap(ptr) {
        const obj = Object.create(RecoveryConsent.prototype);
        obj.__wbg_ptr = ptr;
        RecoveryConsentFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        RecoveryConsentFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_recoveryconsent_free(ptr, 0);
    }
    /**
     * The envelope.
     * @returns {Uint8Array | undefined}
     */
    envelope() {
        const ret = wasm.recoveryconsent_envelope(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * Whether the account has an address.
     * @returns {boolean}
     */
    hasAddress() {
        const ret = wasm.recoveryconsent_hasAddress(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * Whether it is about `address`.
     * @param {string} address
     * @param {Uint8Array | number[]} salt
     * @returns {boolean}
     */
    isFor(address, salt) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(address, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(salt, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.recoveryconsent_isFor(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        return ret !== 0;
    }
    /**
     * Of an account that never signed one.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {RecoveryConsent}
     */
    static none(account, hub_root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.recoveryconsent_none(ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RecoveryConsent.__wrap(ret[0]);
    }
    /**
     * Whether the way back is open.
     * @returns {boolean}
     */
    wayBack() {
        const ret = wasm.recoveryconsent_wayBack(this.__wbg_ptr);
        return ret !== 0;
    }
}
if (Symbol.dispose) RecoveryConsent.prototype[Symbol.dispose] = RecoveryConsent.prototype.free;

/**
 * An account root key.
 */
export class RootKey {
    static __wrap(ptr) {
        const obj = Object.create(RootKey.prototype);
        obj.__wbg_ptr = ptr;
        RootKeyFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        RootKeyFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_rootkey_free(ptr, 0);
    }
    /**
     * The public half of the backup key pair.
     * @returns {Uint8Array}
     */
    backupKey() {
        const ret = wasm.rootkey_backupKey(this.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The backup keys of the account, with the earlier ones that the hub keeps.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[] | null} [earlier]
     * @returns {BackupKeys}
     */
    backupKeys(account, earlier) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = isLikeNone(earlier) ? 0 : passArray8ToWasm0(earlier, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_backupKeys(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return BackupKeys.__wrap(ret[0]);
    }
    /**
     * Signs a device certificate.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} device_key
     * @param {number} issued_at
     * @returns {Uint8Array}
     */
    certifyDevice(account, device_key, issued_at) {
        const val3 = +issued_at;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_certifyDevice(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v4 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v4;
    }
    /**
     * Signs a root key change to `new_root_key`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @param {RootKey} new_root_key
     * @param {Uint8Array | number[] | null | undefined} previous_change
     * @param {Uint8Array[]} keep
     * @param {Uint8Array[]} end
     * @param {number} signed_at
     * @returns {Uint8Array}
     */
    change(account, hub_root_key, new_root_key, previous_change, keep, end, signed_at) {
        _assertClass(new_root_key, RootKey);
        const val6 = +signed_at;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(previous_change) ? 0 : passArray8ToWasm0(previous_change, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(keep, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArrayJsValueToWasm0(end, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr4) { wasm.__externref_drop_slice(ptr4, len4); wasm.__wbindgen_free(ptr4, len4 * 4, 4); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_change(this.__wbg_ptr, ptr0, len0, ptr1, len1, new_root_key.__wbg_ptr, ptr2, len2, ptr3, len3, ptr4, len4, val6);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v7 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v7;
    }
    /**
     * Signs an account deletion.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @param {number} signed_at
     * @returns {SignedStatement}
     */
    deleteAccount(account, hub_root_key, signed_at) {
        const val3 = +signed_at;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_deleteAccount(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStatement.__wrap(ret[0]);
    }
    /**
     * The stored form of the secret key.
     * @returns {Uint8Array}
     */
    exportForDeviceStorage() {
        const ret = wasm.rootkey_exportForDeviceStorage(this.__wbg_ptr);
        return ret;
    }
    /**
     * The root key of a recovery phrase. Throws the [`PhraseFault`]. The
     * buffer is wiped.
     * @param {string} phrase
     * @returns {RootKey}
     */
    static fromPhrase(phrase) {
        const ptr0 = passStringToWasm0(phrase, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rootkey_fromPhrase(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RootKey.__wrap(ret[0]);
    }
    /**
     * Generates a new root key.
     * @returns {RootKey}
     */
    static generate() {
        const ret = wasm.rootkey_generate();
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RootKey.__wrap(ret[0]);
    }
    /**
     * The key id.
     * @returns {Uint8Array}
     */
    keyId() {
        const ret = wasm.rootkey_keyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * Opens the index of a backup.
     * @param {Uint8Array | number[]} sealed
     * @param {Uint8Array | number[]} device_key
     * @param {Uint8Array | number[]} account
     * @param {number} now
     * @returns {Uint8Array}
     */
    openBackup(sealed, device_key, account, now) {
        const val4 = +now;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(sealed, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_openBackup(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v5 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v5;
    }
    /**
     * The recovery phrase, in ASCII. Bytes, because the glue would free a
     * returned string without wiping it.
     * @returns {Uint8Array}
     */
    phrase() {
        const ret = wasm.rootkey_phrase(this.__wbg_ptr);
        return ret;
    }
    /**
     * Signs that this root key takes over with the consent of the lost one.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @param {Uint8Array | number[]} old_root_key
     * @param {Uint8Array | number[] | null | undefined} previous_change
     * @param {Uint8Array[]} end
     * @param {Uint8Array | number[]} consent
     * @param {number} signed_at
     * @returns {Uint8Array}
     */
    recover(account, hub_root_key, old_root_key, previous_change, end, consent, signed_at) {
        const val7 = +signed_at;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(old_root_key, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = isLikeNone(previous_change) ? 0 : passArray8ToWasm0(previous_change, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArrayJsValueToWasm0(end, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArray8ToWasm0(consent, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__externref_drop_slice(ptr4, len4); wasm.__wbindgen_free(ptr4, len4 * 4, 4); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_recover(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val7);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v8 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v8;
    }
    /**
     * Signs that this root key takes the place of the lost `old_root_key`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @param {Uint8Array | number[]} old_root_key
     * @param {Uint8Array | number[] | null | undefined} previous_change
     * @param {Uint8Array[]} keep
     * @param {Uint8Array[]} end
     * @param {number} signed_at
     * @returns {Uint8Array}
     */
    replaceLost(account, hub_root_key, old_root_key, previous_change, keep, end, signed_at) {
        const val7 = +signed_at;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(old_root_key, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = isLikeNone(previous_change) ? 0 : passArray8ToWasm0(previous_change, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArrayJsValueToWasm0(keep, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArrayJsValueToWasm0(end, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr5) { wasm.__externref_drop_slice(ptr5, len5); wasm.__wbindgen_free(ptr5, len5 * 4, 4); }
            if (ptr4) { wasm.__externref_drop_slice(ptr4, len4); wasm.__wbindgen_free(ptr4, len4 * 4, 4); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_replaceLost(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val7);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v8 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v8;
    }
    /**
     * Seals the index of a backup to the key of another phrase.
     * @param {Uint8Array | number[]} sealed
     * @param {Uint8Array | number[]} device_key
     * @param {Uint8Array | number[]} account
     * @param {number} now
     * @param {Uint8Array | number[]} backup_key
     * @returns {Uint8Array}
     */
    resealBackup(sealed, device_key, account, now, backup_key) {
        const val5 = +now;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passArray8ToWasm0(sealed, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(backup_key, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_resealBackup(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val5, ptr3, len3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v6 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v6;
    }
    /**
     * The body of `POST /identity/reservations`.
     * @returns {string}
     */
    reservationBody() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.rootkey_reservationBody(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Loads a root key from its stored form. The buffer is wiped.
     * @param {Uint8Array | number[]} stored
     * @returns {RootKey}
     */
    static restore(stored) {
        const ptr0 = passArray8ToWasm0(stored, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rootkey_restore(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RootKey.__wrap(ret[0]);
    }
    /**
     * Signs a device revocation.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} device_key_id
     * @param {number} signed_at
     * @returns {SignedStatement}
     */
    revokeDevice(account, device_key_id, signed_at) {
        const val3 = +signed_at;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key_id, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.rootkey_revokeDevice(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStatement.__wrap(ret[0]);
    }
    /**
     * Signs the backup key statement.
     * @param {Uint8Array | number[]} account
     * @param {number} number
     * @param {number} signed_at
     * @returns {SignedStatement}
     */
    signBackupKey(account, number, signed_at) {
        const val2 = +number;
        const val3 = +signed_at;
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rootkey_signBackupKey(this.__wbg_ptr, ptr0, len0, val2, val3);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStatement.__wrap(ret[0]);
    }
    /**
     * As `signOpeners`, and adds `opener`.
     * @param {OpenerList} before
     * @param {Uint8Array[]} keep
     * @param {OpenerEntry} opener
     * @param {number} signed_at
     * @returns {SignedOpenerList}
     */
    signOpenersWith(before, keep, opener, signed_at) {
        _assertClass(before, OpenerList);
        _assertClass(opener, OpenerEntry);
        const val2 = +signed_at;
        const ptr0 = passArrayJsValueToWasm0(keep, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rootkey_signOpenersWith(this.__wbg_ptr, before.__wbg_ptr, ptr0, len0, opener.__wbg_ptr, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedOpenerList.__wrap(ret[0]);
    }
    /**
     * Signs the list that follows `before`, with the openers that `keep`
     * names.
     * @param {OpenerList} before
     * @param {Uint8Array[]} keep
     * @param {number} signed_at
     * @returns {SignedOpenerList}
     */
    signOpeners(before, keep, signed_at) {
        _assertClass(before, OpenerList);
        const val2 = +signed_at;
        const ptr0 = passArrayJsValueToWasm0(keep, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rootkey_signOpeners(this.__wbg_ptr, before.__wbg_ptr, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedOpenerList.__wrap(ret[0]);
    }
    /**
     * Signs which address the account has, after `before`.
     * @param {RecoveryConsent} before
     * @param {string | null | undefined} address
     * @param {boolean} way_back
     * @param {number} signed_at
     * @returns {NewRecoveryConsent}
     */
    signRecoveryConsent(before, address, way_back, signed_at) {
        _assertClass(before, RecoveryConsent);
        const val2 = +way_back;
        const val3 = +signed_at;
        var ptr0 = isLikeNone(address) ? 0 : passStringToWasm0(address, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.rootkey_signRecoveryConsent(this.__wbg_ptr, before.__wbg_ptr, ptr0, len0, val2, val3);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return NewRecoveryConsent.__wrap(ret[0]);
    }
    /**
     * The encoded verifying key.
     * @returns {Uint8Array}
     */
    verifyingKey() {
        const ret = wasm.rootkey_verifyingKey(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) RootKey.prototype[Symbol.dispose] = RootKey.prototype.free;

/**
 * What a scanned code says.
 */
export class ScannedCode {
    static __wrap(ptr) {
        const obj = Object.create(ScannedCode.prototype);
        obj.__wbg_ptr = ptr;
        ScannedCodeFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ScannedCodeFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_scannedcode_free(ptr, 0);
    }
    /**
     * The name of the box.
     * @returns {string}
     */
    get boxName() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.scannedcode_boxName(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Whether a new device shows the code.
     * @returns {boolean}
     */
    get shownByNewDevice() {
        const ret = wasm.scannedcode_shownByNewDevice(this.__wbg_ptr);
        return ret !== 0;
    }
}
if (Symbol.dispose) ScannedCode.prototype[Symbol.dispose] = ScannedCode.prototype.free;

/**
 * The copy of the root secret for one opener.
 */
export class SealedToOpener {
    static __wrap(ptr) {
        const obj = Object.create(SealedToOpener.prototype);
        obj.__wbg_ptr = ptr;
        SealedToOpenerFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SealedToOpenerFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_sealedtoopener_free(ptr, 0);
    }
    /**
     * The hash of the opener's public key.
     * @returns {Uint8Array}
     */
    get id() {
        const ret = wasm.sealedtoopener_id(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The copy.
     * @returns {Uint8Array}
     */
    get share() {
        const ret = wasm.sealedtoopener_share(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) SealedToOpener.prototype[Symbol.dispose] = SealedToOpener.prototype.free;

/**
 * A device key fixed to one account and hub.
 */
export class Session {
    static __wrap(ptr) {
        const obj = Object.create(Session.prototype);
        obj.__wbg_ptr = ptr;
        SessionFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SessionFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_session_free(ptr, 0);
    }
    /**
     * The account id in hex.
     * @returns {string}
     */
    accountText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.session_accountText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The account id.
     * @returns {Uint8Array}
     */
    account() {
        const ret = wasm.session_account(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The body of `POST /identity/accounts/{account}/certificates`.
     * @param {Uint8Array | number[]} certificate
     * @param {Uint8Array | number[]} root_key
     * @param {number} device_time
     * @returns {string}
     */
    addDeviceBody(certificate, root_key, device_time) {
        let deferred5_0;
        let deferred5_1;
        try {
            const val3 = +device_time;
            let ptr0, len0, ptr1, len1;
            try {
                ptr0 = passArray8ToWasm0(certificate, wasm.__wbindgen_malloc);
                len0 = WASM_VECTOR_LEN;
                ptr1 = passArray8ToWasm0(root_key, wasm.__wbindgen_malloc);
                len1 = WASM_VECTOR_LEN;
            } catch (e) {
                if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
                if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
                throw e;
            }
            const ret = wasm.session_addDeviceBody(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
            var ptr4 = ret[0];
            var len4 = ret[1];
            if (ret[3]) {
                ptr4 = 0; len4 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred5_0 = ptr4;
            deferred5_1 = len4;
            return getStringFromWasm0(ptr4, len4);
        } finally {
            wasm.__wbindgen_free(deferred5_0, deferred5_1, 1);
        }
    }
    /**
     * The audience.
     * @returns {Uint8Array}
     */
    audience() {
        const ret = wasm.session_audience(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The body of `POST /identity/accounts`.
     * @param {Uint8Array | number[]} certificate
     * @param {Uint8Array | number[]} root_key
     * @param {number} device_time
     * @returns {string}
     */
    createAccountBody(certificate, root_key, device_time) {
        let deferred5_0;
        let deferred5_1;
        try {
            const val3 = +device_time;
            let ptr0, len0, ptr1, len1;
            try {
                ptr0 = passArray8ToWasm0(certificate, wasm.__wbindgen_malloc);
                len0 = WASM_VECTOR_LEN;
                ptr1 = passArray8ToWasm0(root_key, wasm.__wbindgen_malloc);
                len1 = WASM_VECTOR_LEN;
            } catch (e) {
                if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
                if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
                throw e;
            }
            const ret = wasm.session_createAccountBody(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
            var ptr4 = ret[0];
            var len4 = ret[1];
            if (ret[3]) {
                ptr4 = 0; len4 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred5_0 = ptr4;
            deferred5_1 = len4;
            return getStringFromWasm0(ptr4, len4);
        } finally {
            wasm.__wbindgen_free(deferred5_0, deferred5_1, 1);
        }
    }
    /**
     * The key id of the device key.
     * @returns {Uint8Array}
     */
    deviceKeyId() {
        const ret = wasm.session_deviceKeyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The encoded device verifying key.
     * @returns {Uint8Array}
     */
    deviceKey() {
        const ret = wasm.session_deviceKey(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The stored form of the session.
     * @returns {Uint8Array}
     */
    exportForDeviceStorage() {
        const ret = wasm.session_exportForDeviceStorage(this.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * Generates a device key for `account` on the hub `hub_root_key`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} hub_root_key
     * @returns {Session}
     */
    static generate(account, hub_root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_generate(ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return Session.__wrap(ret[0]);
    }
    /**
     * Whether the session signed out.
     * @returns {boolean}
     */
    isSignedOut() {
        const ret = wasm.session_isSignedOut(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The keys of the messenger, with a new MLS identity for a `new` state.
     * @param {boolean} _new
     * @param {bigint} now
     * @returns {MessengerKeys}
     */
    messengerKeys(_new, now) {
        const ret = wasm.session_messengerKeys(this.__wbg_ptr, _new, now);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return MessengerKeys.__wrap(ret[0]);
    }
    /**
     * Opens a share of a key of `organisation`.
     * @param {Uint8Array | number[]} organisation
     * @param {Uint8Array | number[]} expected
     * @param {Uint8Array | number[]} share
     * @returns {OrganisationKey}
     */
    openShare(organisation, expected, share) {
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(organisation, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(expected, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(share, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_openShare(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OrganisationKey.__wrap(ret[0]);
    }
    /**
     * The receiving key envelope of the device.
     * @param {number} issued_at
     * @returns {Uint8Array}
     */
    receivingKey(issued_at) {
        const ret = wasm.session_receivingKey(this.__wbg_ptr, issued_at);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * Asks the other devices of the account to add `opener`.
     * @param {OpenerEntry} opener
     * @param {number} signed_at
     * @returns {Uint8Array}
     */
    requestOpener(opener, signed_at) {
        _assertClass(opener, OpenerEntry);
        const ret = wasm.session_requestOpener(this.__wbg_ptr, opener.__wbg_ptr, signed_at);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * Loads a session from its stored form. The buffer is wiped.
     *
     * The public hub key comes first. The generated glue copies the
     * arguments into WebAssembly memory in order and frees the copies
     * without wiping them if a later conversion throws, so the secret is
     * the last argument it copies.
     * @param {Uint8Array | number[]} hub_root_key
     * @param {Uint8Array | number[]} stored
     * @returns {Session}
     */
    static restore(hub_root_key, stored) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(stored, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_restore(ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return Session.__wrap(ret[0]);
    }
    /**
     * Signs the index of a backup and seals it.
     * @param {Uint8Array | number[]} payload
     * @param {Uint8Array | number[]} backup_key
     * @returns {Uint8Array}
     */
    sealBackup(payload, backup_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(payload, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(backup_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_sealBackup(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v3 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v3;
    }
    /**
     * Signs a comment on a post.
     * @param {Uint8Array | number[]} post_id
     * @param {string} text
     * @param {string | null | undefined} language
     * @param {number} created_at
     * @returns {SignedComment}
     */
    signComment(post_id, text, language, created_at) {
        const val4 = +created_at;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(post_id, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(language) ? 0 : passStringToWasm0(language, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_signComment(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedComment.__wrap(ret[0]);
    }
    /**
     * Signs an image story that names the manifest and its original.
     * @param {Uint8Array | number[]} content_id
     * @param {number} size
     * @param {number} media_type
     * @param {number} width
     * @param {number} height
     * @param {number} aspect_ratio
     * @param {string} alt_text
     * @param {Uint8Array | number[]} manifest
     * @param {StoryDraft} draft
     * @param {number} created_at
     * @returns {SignedStory}
     */
    signImageStory(content_id, size, media_type, width, height, aspect_ratio, alt_text, manifest, draft, created_at) {
        _assertClass(draft, StoryDraft);
        const val4 = +size;
        const val5 = +media_type;
        const val6 = +width;
        const val7 = +height;
        const val8 = +aspect_ratio;
        const val9 = +created_at;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(content_id, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(alt_text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_signImageStory(this.__wbg_ptr, ptr0, len0, val4, val5, val6, val7, val8, ptr1, len1, ptr2, len2, draft.__wbg_ptr, val9);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStory.__wrap(ret[0]);
    }
    /**
     * Signs the media manifest of the draft's originals at `provider`.
     * @param {PostDraft} draft
     * @param {Uint8Array | number[]} provider
     * @param {number} created_at
     * @returns {SignedManifest}
     */
    signManifest(draft, provider, created_at) {
        _assertClass(draft, PostDraft);
        const val2 = +created_at;
        const ptr0 = passArray8ToWasm0(provider, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.session_signManifest(this.__wbg_ptr, draft.__wbg_ptr, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedManifest.__wrap(ret[0]);
    }
    /**
     * Signs out and drops the device key.
     * @param {number} device_time
     * @returns {SignedStatement}
     */
    signOut(device_time) {
        const ret = wasm.session_signOut(this.__wbg_ptr, device_time);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStatement.__wrap(ret[0]);
    }
    /**
     * Signs the post of a draft, naming `manifest` if it has images.
     * @param {PostDraft} draft
     * @param {Uint8Array | number[] | null | undefined} manifest
     * @param {number} created_at
     * @returns {SignedPost}
     */
    signPost(draft, manifest, created_at) {
        _assertClass(draft, PostDraft);
        const val2 = +created_at;
        var ptr0 = isLikeNone(manifest) ? 0 : passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.session_signPost(this.__wbg_ptr, draft.__wbg_ptr, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedPost.__wrap(ret[0]);
    }
    /**
     * The value of the `Whitespace-Signature` header for one request.
     * @param {string} method
     * @param {string} path
     * @param {string} query
     * @param {Uint8Array | number[]} body
     * @param {number} device_time
     * @returns {string}
     */
    signRequest(method, path, query, body, device_time) {
        let deferred7_0;
        let deferred7_1;
        try {
            const val5 = +device_time;
            let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
            try {
                ptr0 = passStringToWasm0(method, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len0 = WASM_VECTOR_LEN;
                ptr1 = passStringToWasm0(path, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len1 = WASM_VECTOR_LEN;
                ptr2 = passStringToWasm0(query, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len2 = WASM_VECTOR_LEN;
                ptr3 = passArray8ToWasm0(body, wasm.__wbindgen_malloc);
                len3 = WASM_VECTOR_LEN;
            } catch (e) {
                if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
                if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
                if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
                if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
                throw e;
            }
            const ret = wasm.session_signRequest(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, val5);
            var ptr6 = ret[0];
            var len6 = ret[1];
            if (ret[3]) {
                ptr6 = 0; len6 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred7_0 = ptr6;
            deferred7_1 = len6;
            return getStringFromWasm0(ptr6, len6);
        } finally {
            wasm.__wbindgen_free(deferred7_0, deferred7_1, 1);
        }
    }
    /**
     * Signs the media manifest of one original for an image story.
     * @param {Uint8Array | number[]} content_id
     * @param {number} size
     * @param {number} media_type
     * @param {number} width
     * @param {number} height
     * @param {number} aspect_ratio
     * @param {string} alt_text
     * @param {Uint8Array | number[]} provider
     * @param {number} created_at
     * @returns {SignedManifest}
     */
    signStoryManifest(content_id, size, media_type, width, height, aspect_ratio, alt_text, provider, created_at) {
        const val4 = +size;
        const val5 = +media_type;
        const val6 = +width;
        const val7 = +height;
        const val8 = +aspect_ratio;
        const val9 = +created_at;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(content_id, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(alt_text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(provider, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.session_signStoryManifest(this.__wbg_ptr, ptr0, len0, val4, val5, val6, val7, val8, ptr1, len1, ptr2, len2, val9);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedManifest.__wrap(ret[0]);
    }
    /**
     * Signs a text story.
     * @param {string} text
     * @param {StoryDraft} draft
     * @param {number} created_at
     * @returns {SignedStory}
     */
    signStory(text, draft, created_at) {
        _assertClass(draft, StoryDraft);
        const val2 = +created_at;
        const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.session_signStory(this.__wbg_ptr, ptr0, len0, draft.__wbg_ptr, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStory.__wrap(ret[0]);
    }
    /**
     * Signs the terms of a collaboration for a side, 1 or 2.
     * @param {Uint8Array | number[]} terms
     * @param {number} side
     * @param {number} signed_at
     * @returns {Uint8Array}
     */
    signTerms(terms, side, signed_at) {
        const val2 = +side;
        const val3 = +signed_at;
        const ptr0 = passArray8ToWasm0(terms, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.session_signTerms(this.__wbg_ptr, ptr0, len0, val2, val3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v4 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v4;
    }
    /**
     * Signs the media manifest of a video story. The draft holds the video
     * alone.
     * @param {PostDraft} draft
     * @param {Uint8Array | number[]} provider
     * @param {number} created_at
     * @returns {SignedManifest}
     */
    signVideoStoryManifest(draft, provider, created_at) {
        _assertClass(draft, PostDraft);
        const val2 = +created_at;
        const ptr0 = passArray8ToWasm0(provider, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.session_signVideoStoryManifest(this.__wbg_ptr, draft.__wbg_ptr, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedManifest.__wrap(ret[0]);
    }
    /**
     * Signs a video story that names the manifest. `content` holds the video
     * alone.
     * @param {PostDraft} content
     * @param {Uint8Array | number[]} manifest
     * @param {StoryDraft} draft
     * @param {number} created_at
     * @returns {SignedStory}
     */
    signVideoStory(content, manifest, draft, created_at) {
        _assertClass(content, PostDraft);
        _assertClass(draft, StoryDraft);
        const val2 = +created_at;
        const ptr0 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.session_signVideoStory(this.__wbg_ptr, content.__wbg_ptr, ptr0, len0, draft.__wbg_ptr, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return SignedStory.__wrap(ret[0]);
    }
}
if (Symbol.dispose) Session.prototype[Symbol.dispose] = Session.prototype.free;

/**
 * A device that is signed in and shows the code itself.
 */
export class ShownApproval {
    static __wrap(ptr) {
        const obj = Object.create(ShownApproval.prototype);
        obj.__wbg_ptr = ptr;
        ShownApprovalFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ShownApprovalFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_shownapproval_free(ptr, 0);
    }
    /**
     * The name of the box.
     * @returns {string}
     */
    boxName() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.shownapproval_boxName(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The text of the code.
     * @returns {string}
     */
    code() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.shownapproval_code(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Makes a code.
     * @param {Uint8Array | number[]} hub_root_key
     * @param {number} system_time
     * @returns {ShownApproval}
     */
    static show(hub_root_key, system_time) {
        const val2 = +system_time;
        const ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.shownapproval_show(ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ShownApproval.__wrap(ret[0]);
    }
    /**
     * Takes the first message in the box, once.
     * @param {Uint8Array | number[]} offer
     * @param {number} system_time
     * @returns {UnconfirmedDevice}
     */
    takeOffer(offer, system_time) {
        const val2 = +system_time;
        const ptr0 = passArray8ToWasm0(offer, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.shownapproval_takeOffer(this.__wbg_ptr, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return UnconfirmedDevice.__wrap(ret[0]);
    }
}
if (Symbol.dispose) ShownApproval.prototype[Symbol.dispose] = ShownApproval.prototype.free;

/**
 * A signed comment.
 */
export class SignedComment {
    static __wrap(ptr) {
        const obj = Object.create(SignedComment.prototype);
        obj.__wbg_ptr = ptr;
        SignedCommentFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SignedCommentFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_signedcomment_free(ptr, 0);
    }
    /**
     * The JSON body.
     * @returns {string}
     */
    get body() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedcomment_body(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The comment id in hex.
     * @returns {string}
     */
    get commentIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedcomment_commentIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The comment id, 33 bytes.
     * @returns {Uint8Array}
     */
    get commentId() {
        const ret = wasm.signedcomment_commentId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The envelope.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.signedcomment_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) SignedComment.prototype[Symbol.dispose] = SignedComment.prototype.free;

/**
 * A signed media manifest.
 */
export class SignedManifest {
    static __wrap(ptr) {
        const obj = Object.create(SignedManifest.prototype);
        obj.__wbg_ptr = ptr;
        SignedManifestFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SignedManifestFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_signedmanifest_free(ptr, 0);
    }
    /**
     * The JSON body.
     * @returns {string}
     */
    get body() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedmanifest_body(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The envelope.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.signedmanifest_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The manifest id in hex.
     * @returns {string}
     */
    get manifestIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedmanifest_manifestIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The manifest id, 33 bytes.
     * @returns {Uint8Array}
     */
    get manifestId() {
        const ret = wasm.signedmanifest_manifestId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) SignedManifest.prototype[Symbol.dispose] = SignedManifest.prototype.free;

/**
 * A new list, with the copies that the hub does not have yet.
 */
export class SignedOpenerList {
    static __wrap(ptr) {
        const obj = Object.create(SignedOpenerList.prototype);
        obj.__wbg_ptr = ptr;
        SignedOpenerListFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SignedOpenerListFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_signedopenerlist_free(ptr, 0);
    }
    /**
     * The envelope of the list.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.signedopenerlist_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The copies.
     * @returns {SealedToOpener[]}
     */
    get shares() {
        const ret = wasm.signedopenerlist_shares(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
}
if (Symbol.dispose) SignedOpenerList.prototype[Symbol.dispose] = SignedOpenerList.prototype.free;

/**
 * A signed post.
 */
export class SignedPost {
    static __wrap(ptr) {
        const obj = Object.create(SignedPost.prototype);
        obj.__wbg_ptr = ptr;
        SignedPostFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SignedPostFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_signedpost_free(ptr, 0);
    }
    /**
     * The JSON body.
     * @returns {string}
     */
    get body() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedpost_body(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The envelope.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.signedpost_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The post id in hex.
     * @returns {string}
     */
    get postIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedpost_postIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The post id, 33 bytes.
     * @returns {Uint8Array}
     */
    get postId() {
        const ret = wasm.signedpost_postId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) SignedPost.prototype[Symbol.dispose] = SignedPost.prototype.free;

/**
 * An envelope and the JSON body that carries it.
 */
export class SignedStatement {
    static __wrap(ptr) {
        const obj = Object.create(SignedStatement.prototype);
        obj.__wbg_ptr = ptr;
        SignedStatementFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SignedStatementFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_signedstatement_free(ptr, 0);
    }
    /**
     * The JSON body.
     * @returns {string}
     */
    get body() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedstatement_body(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The envelope.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.signedstatement_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) SignedStatement.prototype[Symbol.dispose] = SignedStatement.prototype.free;

/**
 * A signed story.
 */
export class SignedStory {
    static __wrap(ptr) {
        const obj = Object.create(SignedStory.prototype);
        obj.__wbg_ptr = ptr;
        SignedStoryFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SignedStoryFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_signedstory_free(ptr, 0);
    }
    /**
     * The JSON body.
     * @returns {string}
     */
    get body() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedstory_body(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The envelope.
     * @returns {Uint8Array}
     */
    get envelope() {
        const ret = wasm.signedstory_envelope(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The story id in hex.
     * @returns {string}
     */
    get storyIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.signedstory_storyIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The story id, 33 bytes.
     * @returns {Uint8Array}
     */
    get storyId() {
        const ret = wasm.signedstory_storyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) SignedStory.prototype[Symbol.dispose] = SignedStory.prototype.free;

/**
 * A staff key.
 */
export class StaffKey {
    static __wrap(ptr) {
        const obj = Object.create(StaffKey.prototype);
        obj.__wbg_ptr = ptr;
        StaffKeyFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        StaffKeyFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_staffkey_free(ptr, 0);
    }
    /**
     * The stored form of the secret key.
     * @returns {Uint8Array}
     */
    exportForDeviceStorage() {
        const ret = wasm.staffkey_exportForDeviceStorage(this.__wbg_ptr);
        return ret;
    }
    /**
     * Generates a new staff key.
     * @returns {StaffKey}
     */
    static generate() {
        const ret = wasm.staffkey_generate();
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return StaffKey.__wrap(ret[0]);
    }
    /**
     * The key id.
     * @returns {Uint8Array}
     */
    keyId() {
        const ret = wasm.staffkey_keyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * Loads a staff key from its stored form. The buffer is wiped.
     * @param {Uint8Array | number[]} stored
     * @returns {StaffKey}
     */
    static restore(stored) {
        const ptr0 = passArray8ToWasm0(stored, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.staffkey_restore(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return StaffKey.__wrap(ret[0]);
    }
    /**
     * The value of the `Whitespace-Signature` header for one staff request.
     * @param {Uint8Array | number[]} hub_root_key
     * @param {Uint8Array | number[]} staff
     * @param {string} method
     * @param {string} path
     * @param {string} query
     * @param {Uint8Array | number[]} body
     * @param {number} device_time
     * @returns {string}
     */
    signRequest(hub_root_key, staff, method, path, query, body, device_time) {
        let deferred9_0;
        let deferred9_1;
        try {
            const val7 = +device_time;
            let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
            try {
                ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
                len0 = WASM_VECTOR_LEN;
                ptr1 = passArray8ToWasm0(staff, wasm.__wbindgen_malloc);
                len1 = WASM_VECTOR_LEN;
                ptr2 = passStringToWasm0(method, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len2 = WASM_VECTOR_LEN;
                ptr3 = passStringToWasm0(path, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len3 = WASM_VECTOR_LEN;
                ptr4 = passStringToWasm0(query, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len4 = WASM_VECTOR_LEN;
                ptr5 = passArray8ToWasm0(body, wasm.__wbindgen_malloc);
                len5 = WASM_VECTOR_LEN;
            } catch (e) {
                if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
                if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
                if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
                if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
                if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
                if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
                throw e;
            }
            const ret = wasm.staffkey_signRequest(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val7);
            var ptr8 = ret[0];
            var len8 = ret[1];
            if (ret[3]) {
                ptr8 = 0; len8 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred9_0 = ptr8;
            deferred9_1 = len8;
            return getStringFromWasm0(ptr8, len8);
        } finally {
            wasm.__wbindgen_free(deferred9_0, deferred9_1, 1);
        }
    }
    /**
     * The encoded verifying key in base64url.
     * @returns {string}
     */
    verifyingKeyText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.staffkey_verifyingKeyText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) StaffKey.prototype[Symbol.dispose] = StaffKey.prototype.free;

/**
 * What a person adds to a story beside its content.
 */
export class StoryDraft {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        StoryDraftFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_storydraft_free(ptr, 0);
    }
    /**
     * A draft with the language `language`, and the paid-partnership label if
     * `paid_partnership`.
     * @param {string | null | undefined} language
     * @param {boolean} paid_partnership
     */
    constructor(language, paid_partnership) {
        const val2 = +paid_partnership;
        var ptr0 = isLikeNone(language) ? 0 : passStringToWasm0(language, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.storydraft_new(ptr0, len0, val2);
        this.__wbg_ptr = ret;
        StoryDraftFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Makes it the draft of a part of a collaboration.
     */
    setForApproval() {
        wasm.storydraft_setForApproval(this.__wbg_ptr);
    }
    /**
     * Mentions an account, 16 bytes.
     * @param {Uint8Array | number[]} account
     */
    setMention(account) {
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.storydraft_setMention(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Puts words on the picture.
     * @param {number} place
     * @param {string} text
     */
    setWords(place, text) {
        const val2 = +place;
        const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.storydraft_setWords(this.__wbg_ptr, val2, ptr0, len0);
    }
}
if (Symbol.dispose) StoryDraft.prototype[Symbol.dispose] = StoryDraft.prototype.free;

/**
 * One part of the terms.
 */
export class TermsPart {
    static __wrap(ptr) {
        const obj = Object.create(TermsPart.prototype);
        obj.__wbg_ptr = ptr;
        TermsPartFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        TermsPartFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_termspart_free(ptr, 0);
    }
    /**
     * The side that delivers it, 1 or 2.
     * @returns {number}
     */
    get by() {
        const ret = wasm.termspart_by(this.__wbg_ptr);
        return ret;
    }
    /**
     * 1 for a post, 2 for a story.
     * @returns {number}
     */
    get kind() {
        const ret = wasm.termspart_kind(this.__wbg_ptr);
        return ret;
    }
    /**
     * The last day on which it goes live, in days since 1970-01-01.
     * @returns {number}
     */
    get lastDay() {
        const ret = wasm.termspart_lastDay(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Its price in euro cents, if it has one.
     * @returns {number | undefined}
     */
    get price() {
        const ret = wasm.termspart_price(this.__wbg_ptr);
        return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
    }
    /**
     * What it shows.
     * @returns {string}
     */
    get shows() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.termspart_shows(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) TermsPart.prototype[Symbol.dispose] = TermsPart.prototype.free;

/**
 * The one device that answered to a shown code.
 */
export class UnconfirmedDevice {
    static __wrap(ptr) {
        const obj = Object.create(UnconfirmedDevice.prototype);
        obj.__wbg_ptr = ptr;
        UnconfirmedDeviceFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        UnconfirmedDeviceFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_unconfirmeddevice_free(ptr, 0);
    }
    /**
     * The device before the person.
     * @param {string} digits
     * @returns {OfferedDevice}
     */
    confirm(digits) {
        const ptr0 = passStringToWasm0(digits, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.unconfirmeddevice_confirm(this.__wbg_ptr, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OfferedDevice.__wrap(ret[0]);
    }
    /**
     * The second message for the box.
     * @returns {Uint8Array}
     */
    nonce() {
        const ret = wasm.unconfirmeddevice_nonce(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) UnconfirmedDevice.prototype[Symbol.dispose] = UnconfirmedDevice.prototype.free;

/**
 * A verified comment, with its times checked by [`number`].
 */
export class VerifiedComment {
    static __wrap(ptr) {
        const obj = Object.create(VerifiedComment.prototype);
        obj.__wbg_ptr = ptr;
        VerifiedCommentFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        VerifiedCommentFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_verifiedcomment_free(ptr, 0);
    }
    /**
     * The writer's account id in hex.
     * @returns {string}
     */
    get accountText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedcomment_accountText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The comment id in hex.
     * @returns {string}
     */
    get commentIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedcomment_commentIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * When the writer's device says it made the comment.
     * @returns {number}
     */
    get createdAt() {
        const ret = wasm.verifiedcomment_createdAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * The language tag, if any.
     * @returns {string | undefined}
     */
    get language() {
        const ret = wasm.verifiedcomment_language(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The post id in hex.
     * @returns {string}
     */
    get postIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedcomment_postIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * When the hub first received the comment, from its record.
     * @returns {number | undefined}
     */
    get receivedAt() {
        const ret = wasm.verifiedcomment_receivedAt(this.__wbg_ptr);
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * The key id of the signing device key.
     * @returns {Uint8Array}
     */
    get signerKeyId() {
        const ret = wasm.verifiedcomment_signerKeyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The text.
     * @returns {string}
     */
    get text() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedcomment_text(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) VerifiedComment.prototype[Symbol.dispose] = VerifiedComment.prototype.free;

/**
 * The verified likes and views of a part, each checked by [`number`].
 */
export class VerifiedFigures {
    static __wrap(ptr) {
        const obj = Object.create(VerifiedFigures.prototype);
        obj.__wbg_ptr = ptr;
        VerifiedFiguresFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        VerifiedFiguresFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_verifiedfigures_free(ptr, 0);
    }
    /**
     * How many accounts liked it.
     * @returns {number}
     */
    get likes() {
        const ret = wasm.verifiedfigures_likes(this.__wbg_ptr);
        return ret;
    }
    /**
     * When the hub took both numbers, by its clock.
     * @returns {number}
     */
    get takenAt() {
        const ret = wasm.verifiedfigures_takenAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * How often it was viewed.
     * @returns {number}
     */
    get views() {
        const ret = wasm.verifiedfigures_views(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) VerifiedFigures.prototype[Symbol.dispose] = VerifiedFigures.prototype.free;

/**
 * A verified post, with its times checked by [`number`].
 */
export class VerifiedPost {
    static __wrap(ptr) {
        const obj = Object.create(VerifiedPost.prototype);
        obj.__wbg_ptr = ptr;
        VerifiedPostFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        VerifiedPostFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_verifiedpost_free(ptr, 0);
    }
    /**
     * The creator's account id in hex.
     * @returns {string}
     */
    get accountText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedpost_accountText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The creator's account id.
     * @returns {Uint8Array}
     */
    get account() {
        const ret = wasm.verifiedpost_account(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The blocks, in order.
     * @returns {PostBlock[]}
     */
    get blocks() {
        const ret = wasm.verifiedpost_blocks(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * When the creator's device says it made the post.
     * @returns {number}
     */
    get createdAt() {
        const ret = wasm.verifiedpost_createdAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * The language tag, if any.
     * @returns {string | undefined}
     */
    get language() {
        const ret = wasm.verifiedpost_language(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The manifest id of a post with media, in hex.
     * @returns {string | undefined}
     */
    get manifestIdText() {
        const ret = wasm.verifiedpost_manifestIdText(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * Whether the post carries the paid-partnership label.
     * @returns {boolean}
     */
    get paidPartnership() {
        const ret = wasm.verifiedpost_paidPartnership(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The post id in hex.
     * @returns {string}
     */
    get postIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedpost_postIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The post id, 33 bytes.
     * @returns {Uint8Array}
     */
    get postId() {
        const ret = wasm.verifiedpost_postId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * When the hub published the post.
     * @returns {number}
     */
    get publishedAt() {
        const ret = wasm.verifiedpost_publishedAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * When the hub first received the post.
     * @returns {number}
     */
    get receivedAt() {
        const ret = wasm.verifiedpost_receivedAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * The key id of the signing device key.
     * @returns {Uint8Array}
     */
    get signerKeyId() {
        const ret = wasm.verifiedpost_signerKeyId(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) VerifiedPost.prototype[Symbol.dispose] = VerifiedPost.prototype.free;

/**
 * A verified story, with its times checked by [`number`].
 */
export class VerifiedStory {
    static __wrap(ptr) {
        const obj = Object.create(VerifiedStory.prototype);
        obj.__wbg_ptr = ptr;
        VerifiedStoryFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        VerifiedStoryFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_verifiedstory_free(ptr, 0);
    }
    /**
     * The creator's account id in hex.
     * @returns {string}
     */
    get accountText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedstory_accountText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The alt text of an image story.
     * @returns {string | undefined}
     */
    get altText() {
        const ret = wasm.verifiedstory_altText(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The aspect ratio code of an image story.
     * @returns {number | undefined}
     */
    get aspectRatio() {
        const ret = wasm.verifiedstory_aspectRatio(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * When the creator's device says it made the story.
     * @returns {number}
     */
    get createdAt() {
        const ret = wasm.verifiedstory_createdAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * When the story ends.
     * @returns {number}
     */
    get expiresAt() {
        const ret = wasm.verifiedstory_expiresAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * Whether the story was signed with a mention.
     * @returns {boolean}
     */
    get hasMention() {
        const ret = wasm.verifiedstory_hasMention(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The provider ids of an image story's original, hex.
     * @returns {string[]}
     */
    get imageLocations() {
        const ret = wasm.verifiedstory_imageLocations(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The media type code of an image story's original.
     * @returns {number | undefined}
     */
    get imageMediaType() {
        const ret = wasm.verifiedstory_imageMediaType(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * The content id of an image story's original, hex.
     * @returns {string | undefined}
     */
    get imageOriginal() {
        const ret = wasm.verifiedstory_imageOriginal(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The size in bytes of an image story's original.
     * @returns {number | undefined}
     */
    get imageSize() {
        const ret = wasm.verifiedstory_imageSize(this.__wbg_ptr);
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * `"text"`, `"image"` or `"video"`.
     * @returns {string}
     */
    get kind() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedstory_kind(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The language tag, if any.
     * @returns {string | undefined}
     */
    get language() {
        const ret = wasm.verifiedstory_language(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The manifest id of an image story, hex.
     * @returns {string | undefined}
     */
    get manifestIdText() {
        const ret = wasm.verifiedstory_manifestIdText(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * The account the story mentions, hex, if the opening opened it.
     * @returns {string | undefined}
     */
    get mentionedText() {
        const ret = wasm.verifiedstory_mentionedText(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * Whether the story carries the paid-partnership label.
     * @returns {boolean}
     */
    get paidPartnership() {
        const ret = wasm.verifiedstory_paidPartnership(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * When the hub published the story, from its record.
     * @returns {number}
     */
    get publishedAt() {
        const ret = wasm.verifiedstory_publishedAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * When the hub received the story, from its record.
     * @returns {number}
     */
    get receivedAt() {
        const ret = wasm.verifiedstory_receivedAt(this.__wbg_ptr);
        return ret;
    }
    /**
     * The story id in hex.
     * @returns {string}
     */
    get storyIdText() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedstory_storyIdText(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The text of a text story, empty for another.
     * @returns {string}
     */
    get text() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.verifiedstory_text(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The video of a video story, as a block of a post.
     * @returns {PostBlock | undefined}
     */
    get video() {
        const ret = wasm.verifiedstory_video(this.__wbg_ptr);
        return ret === 0 ? undefined : PostBlock.__wrap(ret);
    }
    /**
     * The place of the words on the picture, if there are any.
     * @returns {number | undefined}
     */
    get wordsPlace() {
        const ret = wasm.verifiedstory_wordsPlace(this.__wbg_ptr);
        return ret === 0xFFFFFF ? undefined : ret;
    }
    /**
     * The words on the picture, if there are any.
     * @returns {string | undefined}
     */
    get wordsText() {
        const ret = wasm.verifiedstory_wordsText(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
}
if (Symbol.dispose) VerifiedStory.prototype[Symbol.dispose] = VerifiedStory.prototype.free;

/**
 * A verified signature under the terms, with its time checked by [`number`].
 */
export class VerifiedTermsSignature {
    static __wrap(ptr) {
        const obj = Object.create(VerifiedTermsSignature.prototype);
        obj.__wbg_ptr = ptr;
        VerifiedTermsSignatureFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        VerifiedTermsSignatureFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_verifiedtermssignature_free(ptr, 0);
    }
    /**
     * Whether the person is the side. It does not say whether the side is
     * an organisation.
     * @returns {boolean}
     */
    get forItself() {
        const ret = wasm.verifiedtermssignature_forItself(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * When the device of the person says it signed.
     * @returns {number}
     */
    get signedAt() {
        const ret = wasm.verifiedtermssignature_signedAt(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) VerifiedTermsSignature.prototype[Symbol.dispose] = VerifiedTermsSignature.prototype.free;

/**
 * What a decoder needs of a video that no clean copy can hold. The lists have
 * one entry for each picture, in the order of decoding.
 */
export class VideoSource {
    static __wrap(ptr) {
        const obj = Object.create(VideoSource.prototype);
        obj.__wbg_ptr = ptr;
        VideoSourceFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        VideoSourceFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_videosource_free(ptr, 0);
    }
    /**
     * The codec, as `VideoDecoderConfig` takes it.
     * @returns {string}
     */
    get codec() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.videosource_codec(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The colours that the file states beside the pictures, as in `EncodedVideo`.
     * @returns {Uint16Array}
     */
    get colour() {
        const ret = wasm.videosource_colour(this.__wbg_ptr);
        var v1 = getArrayU16FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 2, 2);
        return v1;
    }
    /**
     * Whether a colour has more than 8 bits.
     * @returns {boolean}
     */
    get deep() {
        const ret = wasm.videosource_deep(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * The `description` of a `VideoDecoderConfig`.
     * @returns {Uint8Array}
     */
    get description() {
        const ret = wasm.videosource_description(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The height, as the width.
     * @returns {number}
     */
    get height() {
        const ret = wasm.videosource_height(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * 1 for each where decoding can start, and 0 for the others.
     * @returns {Uint8Array}
     */
    get keys() {
        const ret = wasm.videosource_keys(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * How long it plays, in microseconds.
     * @returns {number}
     */
    get micros() {
        const ret = wasm.videosource_micros(this.__wbg_ptr);
        return ret;
    }
    /**
     * Whether a player turns the picture onto its side.
     * @returns {boolean}
     */
    get onItsSide() {
        const ret = wasm.videosource_onItsSide(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * Where each picture starts in the file.
     * @returns {Float64Array}
     */
    get places() {
        const ret = wasm.videosource_places(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * How many bytes each has.
     * @returns {Uint32Array}
     */
    get sizes() {
        const ret = wasm.videosource_sizes(this.__wbg_ptr);
        var v1 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * When each is shown, in microseconds. Below 0 for one that only others need.
     * @returns {Float64Array}
     */
    get times() {
        const ret = wasm.videosource_times(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * The width that shows, before the picture is turned.
     * @returns {number}
     */
    get width() {
        const ret = wasm.videosource_width(this.__wbg_ptr);
        return ret >>> 0;
    }
}
if (Symbol.dispose) VideoSource.prototype[Symbol.dispose] = VideoSource.prototype.free;

/**
 * The directory state of one viewer.
 */
export class ViewerState {
    static __wrap(ptr) {
        const obj = Object.create(ViewerState.prototype);
        obj.__wbg_ptr = ptr;
        ViewerStateFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ViewerStateFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_viewerstate_free(ptr, 0);
    }
    /**
     * Adds a hub key certificate.
     * @param {Uint8Array | number[]} envelope
     * @param {number} system_time
     */
    addHubKeyCertificate(envelope, system_time) {
        const val2 = +system_time;
        const ptr0 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.viewerstate_addHubKeyCertificate(this.__wbg_ptr, ptr0, len0, val2);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Verifies a backup key statement.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} statement
     * @param {Uint8Array | number[] | null | undefined} held
     * @param {number} system_time
     * @returns {HeldBackupKey}
     */
    backupKey(account, statement, held, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(statement, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(held) ? 0 : passArray8ToWasm0(held, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_backupKey(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return HeldBackupKey.__wrap(ret[0]);
    }
    /**
     * The directory time floor.
     * @returns {number}
     */
    clockFloor() {
        const ret = wasm.viewerstate_clockFloor(this.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The stored form of the state.
     * @returns {Uint8Array}
     */
    exportForDeviceStorage() {
        const ret = wasm.viewerstate_exportForDeviceStorage(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
    /**
     * The verified standings of the device keys of `account`, in JSON.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array[]} standings
     * @param {bigint} now
     * @returns {string}
     */
    keyStandings(account, standings, now) {
        let deferred5_0;
        let deferred5_1;
        try {
            const val3 = BigInt.asIntN(64, now);
            let ptr0, len0, ptr1, len1;
            try {
                ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
                len0 = WASM_VECTOR_LEN;
                ptr1 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
                len1 = WASM_VECTOR_LEN;
            } catch (e) {
                if (ptr1) { wasm.__externref_drop_slice(ptr1, len1); wasm.__wbindgen_free(ptr1, len1 * 4, 4); }
                if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
                throw e;
            }
            const ret = wasm.viewerstate_keyStandings(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
            var ptr4 = ret[0];
            var len4 = ret[1];
            if (ret[3]) {
                ptr4 = 0; len4 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred5_0 = ptr4;
            deferred5_1 = len4;
            return getStringFromWasm0(ptr4, len4);
        } finally {
            wasm.__wbindgen_free(deferred5_0, deferred5_1, 1);
        }
    }
    /**
     * Whether the state knows a revocation of the device key.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} device_key_id
     * @returns {boolean}
     */
    knowsRevocation(account, device_key_id) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key_id, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_knowsRevocation(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] !== 0;
    }
    /**
     * When the last replacement of a lost root key was signed, if any.
     * @param {Uint8Array | number[]} account
     * @returns {number | undefined}
     */
    lostKeyReplacedAt(account) {
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.viewerstate_lostKeyReplacedAt(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * A new state for the hub `hub_root_key`.
     * @param {Uint8Array | number[]} hub_root_key
     */
    constructor(hub_root_key) {
        const ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.viewerstate_new(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        ViewerStateFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Pins the account's own root key.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} root_key
     */
    pinOwnRootKey(account, root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_pinOwnRootKey(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Pins the root key of an organisation that replaced a lost one, if it
     * is `agreed`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} envelope
     * @param {Uint8Array[]} changes
     * @param {Uint8Array | number[]} agreed
     * @param {number} system_time
     * @returns {number}
     */
    pinReplacedRootKey(account, envelope, changes, agreed, system_time) {
        const val5 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(changes, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(agreed, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_pinReplacedRootKey(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, val5);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * Pins a root key from a root key statement and the root key changes
     * served with it.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} envelope
     * @param {Uint8Array[]} changes
     * @param {number} system_time
     * @returns {number}
     */
    pinRootKey(account, envelope, changes, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(changes, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_pinRootKey(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The pinned root key of `account`, if any.
     * @param {Uint8Array | number[]} account
     * @returns {Uint8Array | undefined}
     */
    pinnedRootKey(account) {
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.viewerstate_pinnedRootKey(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        let v2;
        if (ret[0] !== 0) {
            v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v2;
    }
    /**
     * When the last way back in the pin was signed.
     * @param {Uint8Array | number[]} account
     * @returns {number | undefined}
     */
    recoveredAt(account) {
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.viewerstate_recoveredAt(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * The way back of `account` in what the hub served. Pins nothing.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} envelope
     * @param {Uint8Array[]} changes
     * @param {number} system_time
     * @returns {Recovery | undefined}
     */
    recovery(account, envelope, changes, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(changes, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_recovery(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] === 0 ? undefined : Recovery.__wrap(ret[0]);
    }
    /**
     * Loads a stored state. A state that restores in the Rust core must
     * also have a floor at or below [`MAX_TIME`] to restore through this
     * adapter; a higher floor fails with
     * [`InvalidInput`](ErrorCode::InvalidInput).
     * @param {Uint8Array | number[]} hub_root_key
     * @param {Uint8Array | number[]} stored
     * @param {number} system_time
     * @returns {ViewerState}
     */
    static restore(hub_root_key, stored, system_time) {
        const val3 = +system_time;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(stored, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_restore(ptr0, len0, ptr1, len1, val3);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ViewerState.__wrap(ret[0]);
    }
    /**
     * When each root key change that lists the device key was signed.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} device_key_id
     * @param {boolean} ended
     * @returns {Float64Array}
     */
    rootKeyChangesNaming(account, device_key_id, ended) {
        const val3 = +ended;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key_id, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_rootKeyChangesNaming(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v4 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v4;
    }
    /**
     * The verified root key changes that lead to the pinned root key.
     * @param {Uint8Array | number[]} account
     * @returns {Uint8Array[]}
     */
    rootKeyChanges(account) {
        const ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.viewerstate_rootKeyChanges(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v2;
    }
    /**
     * When the change that replaced the root key was signed, if one did.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} root_key
     * @returns {number | undefined}
     */
    rootKeyReplacedAt(account, root_key) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(root_key, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_rootKeyReplacedAt(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * Signs in with `opener` on a device that knows nothing of the account.
     * @param {Opener} opener
     * @param {Uint8Array | number[]} share
     * @param {Uint8Array | number[]} openers
     * @param {Uint8Array | number[]} statement
     * @param {Uint8Array[]} changes
     * @param {number} system_time
     * @returns {OpenedAccount}
     */
    signIn(opener, share, openers, statement, changes, system_time) {
        _assertClass(opener, Opener);
        const val5 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passArray8ToWasm0(share, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(openers, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(statement, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(changes, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_signIn(this.__wbg_ptr, opener.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, val5);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OpenedAccount.__wrap(ret[0]);
    }
    /**
     * The root key that a root key statement names.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} envelope
     * @param {number} system_time
     * @returns {Uint8Array}
     */
    statedRootKey(account, envelope, system_time) {
        const val3 = +system_time;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_statedRootKey(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v4 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v4;
    }
    /**
     * Pins the root key of `recovery`, after the person was told.
     * @param {Recovery} recovery
     * @param {number} system_time
     * @returns {number}
     */
    takeRecovery(recovery, system_time) {
        _assertClass(recovery, Recovery);
        const ret = wasm.viewerstate_takeRecovery(this.__wbg_ptr, recovery.__wbg_ptr, system_time);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * Verifies a published comment.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} comment
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_post
     * @param {number} system_time
     * @returns {VerifiedComment}
     */
    verifyComment(record, comment, standings, requested_post, system_time) {
        const val5 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(comment, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(requested_post, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyComment(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, val5);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedComment.__wrap(ret[0]);
    }
    /**
     * Verifies the derivation of a video or a recording of a post.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} post
     * @param {Uint8Array | number[]} manifest
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_post
     * @param {Uint8Array | number[]} original
     * @param {Uint8Array | number[]} derivation
     * @param {number} system_time
     * @returns {DerivedObject[]}
     */
    verifyDerivation(record, post, manifest, standings, requested_post, original, derivation, system_time) {
        const val8 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(post, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(requested_post, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArray8ToWasm0(original, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
            ptr6 = passArray8ToWasm0(derivation, wasm.__wbindgen_malloc);
            len6 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr6) { wasm.__wbindgen_free(ptr6, len6 * 1, 1); }
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyDerivation(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6, val8);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v9 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v9;
    }
    /**
     * Verifies the derivation of a video or a recording of a draft.
     * @param {Uint8Array | number[]} draft
     * @param {boolean} is_story
     * @param {Uint8Array | number[]} manifest
     * @param {number} manifest_received_at
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested
     * @param {Uint8Array | number[]} account
     * @param {number} received_at
     * @param {Uint8Array | number[]} original
     * @param {Uint8Array | number[]} derivation
     * @param {number} system_time
     * @returns {DerivedObject[]}
     */
    verifyDraftDerivation(draft, is_story, manifest, manifest_received_at, standings, requested, account, received_at, original, derivation, system_time) {
        const val8 = +is_story;
        const val9 = +manifest_received_at;
        const val10 = +received_at;
        const val11 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6;
        try {
            ptr0 = passArray8ToWasm0(draft, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(requested, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArray8ToWasm0(original, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
            ptr6 = passArray8ToWasm0(derivation, wasm.__wbindgen_malloc);
            len6 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr6) { wasm.__wbindgen_free(ptr6, len6 * 1, 1); }
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyDraftDerivation(this.__wbg_ptr, ptr0, len0, val8, ptr1, len1, val9, ptr2, len2, ptr3, len3, ptr4, len4, val10, ptr5, len5, ptr6, len6, val11);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v12 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v12;
    }
    /**
     * Verifies the draft of a part of a collaboration.
     * @param {Uint8Array | number[]} post
     * @param {Uint8Array | number[] | null | undefined} manifest
     * @param {number | null | undefined} manifest_received_at
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_post
     * @param {Uint8Array | number[]} account
     * @param {number} received_at
     * @param {number} system_time
     * @returns {VerifiedPost}
     */
    verifyDraft(post, manifest, manifest_received_at, standings, requested_post, account, received_at, system_time) {
        const val6 = +(isLikeNone(manifest_received_at) ? 0 : manifest_received_at);
        const val7 = +received_at;
        const val8 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4;
        try {
            ptr0 = passArray8ToWasm0(post, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = isLikeNone(manifest) ? 0 : passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(requested_post, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyDraft(this.__wbg_ptr, ptr0, len0, ptr1, len1, !isLikeNone(manifest_received_at), val6, ptr2, len2, ptr3, len3, ptr4, len4, val7, val8);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedPost.__wrap(ret[0]);
    }
    /**
     * Verifies the likes and views of a part of a collaboration.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} draft
     * @param {Uint8Array | number[]} account
     * @param {number} system_time
     * @returns {VerifiedFigures}
     */
    verifyFigures(record, draft, account, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(draft, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyFigures(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedFigures.__wrap(ret[0]);
    }
    /**
     * Verifies the derivations of the images of a post.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} post
     * @param {Uint8Array | number[]} manifest
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_post
     * @param {Uint8Array[]} derivations
     * @param {number} system_time
     * @returns {ImageVersion[]}
     */
    verifyImageVersions(record, post, manifest, standings, requested_post, derivations, system_time) {
        const val7 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(post, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(requested_post, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArrayJsValueToWasm0(derivations, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr5) { wasm.__externref_drop_slice(ptr5, len5); wasm.__wbindgen_free(ptr5, len5 * 4, 4); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyImageVersions(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val7);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v8 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v8;
    }
    /**
     * Verifies that a device of `account` asks for an opener.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} standing
     * @param {Uint8Array | number[]} request
     * @param {number} system_time
     * @returns {OpenerEntry}
     */
    verifyOpenerRequest(account, standing, request, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(standing, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(request, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyOpenerRequest(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OpenerEntry.__wrap(ret[0]);
    }
    /**
     * Verifies the list of the openers of `account`.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} envelope
     * @param {Uint8Array | number[] | null | undefined} newest
     * @param {number} system_time
     * @returns {OpenerList}
     */
    verifyOpeners(account, envelope, newest, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(newest) ? 0 : passArray8ToWasm0(newest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyOpeners(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return OpenerList.__wrap(ret[0]);
    }
    /**
     * Verifies a comment of the viewer's own account.
     * @param {Uint8Array | number[]} comment
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} account
     * @param {number} received_at
     * @param {number} system_time
     * @returns {VerifiedComment}
     */
    verifyOwnComment(comment, standings, account, received_at, system_time) {
        const val4 = +received_at;
        const val5 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(comment, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__externref_drop_slice(ptr1, len1); wasm.__wbindgen_free(ptr1, len1 * 4, 4); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyOwnComment(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4, val5);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedComment.__wrap(ret[0]);
    }
    /**
     * Verifies a published post.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} post
     * @param {Uint8Array | number[] | null | undefined} manifest
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[] | null | undefined} requested_post
     * @param {Uint8Array | number[] | null | undefined} requested_account
     * @param {number} system_time
     * @returns {VerifiedPost}
     */
    verifyPost(record, post, manifest, standings, requested_post, requested_account, system_time) {
        const val7 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(post, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(manifest) ? 0 : passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = isLikeNone(requested_post) ? 0 : passArray8ToWasm0(requested_post, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = isLikeNone(requested_account) ? 0 : passArray8ToWasm0(requested_account, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyPost(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val7);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedPost.__wrap(ret[0]);
    }
    /**
     * Verifies a provider entry and returns the provider's base URLs.
     * @param {Uint8Array | number[]} provider
     * @param {Uint8Array | number[]} envelope
     * @param {number} system_time
     * @returns {string[]}
     */
    verifyProviderEntry(provider, envelope, system_time) {
        const val3 = +system_time;
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passArray8ToWasm0(provider, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyProviderEntry(this.__wbg_ptr, ptr0, len0, ptr1, len1, val3);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v4 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v4;
    }
    /**
     * Verifies what the root key says of the account's address.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} envelope
     * @param {Uint8Array | number[] | null | undefined} newest
     * @param {number} system_time
     * @returns {RecoveryConsent}
     */
    verifyRecoveryConsent(account, envelope, newest, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(newest) ? 0 : passArray8ToWasm0(newest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyRecoveryConsent(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return RecoveryConsent.__wrap(ret[0]);
    }
    /**
     * Verifies the derivation of a video or a recording of a draft that the
     * members of an organisation share.
     * @param {Uint8Array | number[]} manifest
     * @param {number} manifest_received_at
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} original
     * @param {boolean} is_sound
     * @param {Uint8Array | number[]} derivation
     * @param {number} system_time
     * @returns {DerivedObject[]}
     */
    verifySharedDerivation(manifest, manifest_received_at, standings, account, original, is_sound, derivation, system_time) {
        const val6 = +manifest_received_at;
        const val7 = +is_sound;
        const val8 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4;
        try {
            ptr0 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(original, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(derivation, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__externref_drop_slice(ptr1, len1); wasm.__wbindgen_free(ptr1, len1 * 4, 4); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifySharedDerivation(this.__wbg_ptr, ptr0, len0, val6, ptr1, len1, ptr2, len2, ptr3, len3, val7, ptr4, len4, val8);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v9 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v9;
    }
    /**
     * When the hub recorded the device key, if the key standing answer says
     * that it acts for the account.
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} device_key_id
     * @param {Uint8Array | number[]} envelope
     * @param {number} system_time
     * @returns {number | undefined}
     */
    verifyStanding(account, device_key_id, envelope, system_time) {
        const val4 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2;
        try {
            ptr0 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(device_key_id, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyStanding(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, val4);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * Verifies the derivation of the video of a story, for a moderator's
     * case also after the story's end.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} story
     * @param {Uint8Array | number[]} manifest
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_story
     * @param {Uint8Array | number[]} requested_account
     * @param {Uint8Array | number[]} derivation
     * @param {number} system_time
     * @param {boolean} for_case
     * @returns {DerivedObject[]}
     */
    verifyStoryDerivation(record, story, manifest, standings, requested_story, requested_account, derivation, system_time, for_case) {
        const val8 = +system_time;
        const val9 = +for_case;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(story, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(requested_story, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArray8ToWasm0(requested_account, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
            ptr6 = passArray8ToWasm0(derivation, wasm.__wbindgen_malloc);
            len6 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr6) { wasm.__wbindgen_free(ptr6, len6 * 1, 1); }
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyStoryDerivation(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6, val8, val9);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v10 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v10;
    }
    /**
     * Verifies the draft of a part that is a story.
     * @param {Uint8Array | number[]} story
     * @param {Uint8Array | number[] | null | undefined} manifest
     * @param {number | null | undefined} manifest_received_at
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_story
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[] | null | undefined} mention
     * @param {number} received_at
     * @param {number} system_time
     * @returns {VerifiedStory}
     */
    verifyStoryDraft(story, manifest, manifest_received_at, standings, requested_story, account, mention, received_at, system_time) {
        const val7 = +(isLikeNone(manifest_received_at) ? 0 : manifest_received_at);
        const val8 = +received_at;
        const val9 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
        try {
            ptr0 = passArray8ToWasm0(story, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = isLikeNone(manifest) ? 0 : passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(requested_story, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = isLikeNone(mention) ? 0 : passArray8ToWasm0(mention, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__externref_drop_slice(ptr2, len2); wasm.__wbindgen_free(ptr2, len2 * 4, 4); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyStoryDraft(this.__wbg_ptr, ptr0, len0, ptr1, len1, !isLikeNone(manifest_received_at), val7, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val8, val9);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedStory.__wrap(ret[0]);
    }
    /**
     * Verifies the story a moderation case names, also after its end.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} story
     * @param {Uint8Array | number[] | null | undefined} manifest
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_story
     * @param {Uint8Array | number[]} requested_account
     * @param {Uint8Array | number[] | null | undefined} mention
     * @param {number} system_time
     * @returns {VerifiedStory}
     */
    verifyStoryForCase(record, story, manifest, standings, requested_story, requested_account, mention, system_time) {
        const val8 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(story, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(manifest) ? 0 : passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(requested_story, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = passArray8ToWasm0(requested_account, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
            ptr6 = isLikeNone(mention) ? 0 : passArray8ToWasm0(mention, wasm.__wbindgen_malloc);
            len6 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr6) { wasm.__wbindgen_free(ptr6, len6 * 1, 1); }
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyStoryForCase(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, ptr6, len6, val8);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedStory.__wrap(ret[0]);
    }
    /**
     * Verifies one story of an account's list.
     * @param {Uint8Array | number[]} record
     * @param {Uint8Array | number[]} story
     * @param {Uint8Array | number[] | null | undefined} manifest
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} requested_account
     * @param {Uint8Array | number[] | null | undefined} mention
     * @param {number} system_time
     * @returns {VerifiedStory}
     */
    verifyStory(record, story, manifest, standings, requested_account, mention, system_time) {
        const val7 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5;
        try {
            ptr0 = passArray8ToWasm0(record, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(story, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = isLikeNone(manifest) ? 0 : passArray8ToWasm0(manifest, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
            ptr4 = passArray8ToWasm0(requested_account, wasm.__wbindgen_malloc);
            len4 = WASM_VECTOR_LEN;
            ptr5 = isLikeNone(mention) ? 0 : passArray8ToWasm0(mention, wasm.__wbindgen_malloc);
            len5 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr5) { wasm.__wbindgen_free(ptr5, len5 * 1, 1); }
            if (ptr4) { wasm.__wbindgen_free(ptr4, len4 * 1, 1); }
            if (ptr3) { wasm.__externref_drop_slice(ptr3, len3); wasm.__wbindgen_free(ptr3, len3 * 4, 4); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyStory(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, ptr5, len5, val7);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedStory.__wrap(ret[0]);
    }
    /**
     * Verifies a side's signature under the terms of a collaboration.
     * @param {Uint8Array | number[]} signature
     * @param {Uint8Array[]} standings
     * @param {Uint8Array | number[]} account
     * @param {Uint8Array | number[]} terms
     * @param {number} side
     * @param {number} received_at
     * @param {number} system_time
     * @returns {VerifiedTermsSignature}
     */
    verifyTerms(signature, standings, account, terms, side, received_at, system_time) {
        const val5 = +side;
        const val6 = +received_at;
        const val7 = +system_time;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passArray8ToWasm0(signature, wasm.__wbindgen_malloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArrayJsValueToWasm0(standings, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passArray8ToWasm0(account, wasm.__wbindgen_malloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passArray8ToWasm0(terms, wasm.__wbindgen_malloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__externref_drop_slice(ptr1, len1); wasm.__wbindgen_free(ptr1, len1 * 4, 4); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.viewerstate_verifyTerms(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, val5, val6, val7);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return VerifiedTermsSignature.__wrap(ret[0]);
    }
}
if (Symbol.dispose) ViewerState.prototype[Symbol.dispose] = ViewerState.prototype.free;

/**
 * The first fault of a draft, or `undefined` if it can be signed.
 * @param {PostDraft} draft
 * @returns {DraftFault | undefined}
 */
export function checkPostDraft(draft) {
    _assertClass(draft, PostDraft);
    const ret = wasm.checkPostDraft(draft.__wbg_ptr);
    return ret === 0 ? undefined : DraftFault.__wrap(ret);
}

/**
 * Writes the clean copy of the sound in `files`.
 * @param {CopyHost} files
 * @returns {CleanFile}
 */
export function cleanSound(files) {
    const ret = wasm.cleanSound(files);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return CleanFile.__wrap(ret[0]);
}

/**
 * Writes the clean copy of the video in `files`.
 * @param {CopyHost} files
 * @param {number} max_duration_secs
 * @returns {CleanVideo}
 */
export function cleanVideo(files, max_duration_secs) {
    const ret = wasm.cleanVideo(files, max_duration_secs);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return CleanVideo.__wrap(ret[0]);
}

/**
 * The content id of `data`, 33 bytes.
 * @param {Uint8Array | number[]} data
 * @returns {Uint8Array}
 */
export function contentId(data) {
    const ptr0 = passArray8ToWasm0(data, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.contentId(ptr0, len0);
    var v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    return v2;
}

/**
 * The content id of `data`, 66 lowercase hex digits.
 * @param {Uint8Array | number[]} data
 * @returns {string}
 */
export function contentIdText(data) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passArray8ToWasm0(data, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.contentIdText(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * Writes the clean copy of a converted video.
 * @param {CopyHost} files
 * @param {EncodedVideo} video
 * @param {number} max_duration_secs
 * @returns {CleanVideo}
 */
export function convertedVideo(files, video, max_duration_secs) {
    const ret = wasm.convertedVideo(files, video, max_duration_secs);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return CleanVideo.__wrap(ret[0]);
}

/**
 * The modules of the QR code for an approval code.
 * @param {string} text
 * @returns {Uint8Array}
 */
export function drawCode(text) {
    const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.drawCode(ptr0, len0);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    return v2;
}

/**
 * Every error code, so the TypeScript side can check its list.
 * @returns {string[]}
 */
export function errorCodes() {
    const ret = wasm.errorCodes();
    var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
    wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
    return v1;
}

/**
 * The audience of the hub whose root key is `hub_root_key`.
 * @param {Uint8Array | number[]} hub_root_key
 * @returns {Uint8Array}
 */
export function hubAudience(hub_root_key) {
    const ptr0 = passArray8ToWasm0(hub_root_key, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.hubAudience(ptr0, len0);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    return v2;
}

/**
 * The largest original, in bytes, the hub accepts: the draft check's limit.
 * @returns {number}
 */
export function hubImageMaxBytes() {
    const ret = wasm.hubImageMaxBytes();
    return ret;
}

/**
 * The media type codes the hub accepts for originals.
 * @returns {Uint16Array}
 */
export function hubImageTypes() {
    const ret = wasm.hubImageTypes();
    var v1 = getArrayU16FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 2, 2);
    return v1;
}

/**
 * The media type code of a MIME type, if the protocol names it.
 * @param {string} mime
 * @returns {number | undefined}
 */
export function mediaTypeCode(mime) {
    const ptr0 = passStringToWasm0(mime, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.mediaTypeCode(ptr0, len0);
    return ret === 0xFFFFFF ? undefined : ret;
}

/**
 * The MIME type of a media type code, if this version knows it.
 * @param {number} code
 * @returns {string | undefined}
 */
export function mediaTypeMime(code) {
    const ret = wasm.mediaTypeMime(code);
    let v1;
    if (ret[0] !== 0) {
        v1 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v1;
}

/**
 * The post id of a post envelope, 66 lowercase hex digits.
 * @param {Uint8Array | number[]} envelope
 * @returns {string}
 */
export function postIdText(envelope) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passArray8ToWasm0(envelope, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.postIdText(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Reads the text of an approval code.
 * @param {string} text
 * @returns {ScannedCode}
 */
export function readApprovalCode(text) {
    const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.readApprovalCode(ptr0, len0);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return ScannedCode.__wrap(ret[0]);
}

/**
 * The text of a QR code in a picture.
 * @param {Uint8Array | number[]} luma
 * @param {number} width
 * @param {number} height
 * @returns {string | undefined}
 */
export function readCode(luma, width, height) {
    const val2 = +width;
    const val3 = +height;
    const ptr0 = passArray8ToWasm0(luma, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.readCode(ptr0, len0, val2, val3);
    let v4;
    if (ret[0] !== 0) {
        v4 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v4;
}

/**
 * Reads one version of the terms of a collaboration.
 * @param {Uint8Array | number[]} terms
 * @returns {CollaborationTerms}
 */
export function readTerms(terms) {
    const ptr0 = passArray8ToWasm0(terms, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.readTerms(ptr0, len0);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return CollaborationTerms.__wrap(ret[0]);
}

/**
 * The SHA-256 of `data`, 64 lowercase hex digits.
 * @param {Uint8Array | number[]} data
 * @returns {string}
 */
export function sha256Text(data) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passArray8ToWasm0(data, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.sha256Text(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * The code of what is wrong with the words of a story, or `undefined`.
 * @param {number} place
 * @param {string} text
 * @returns {string | undefined}
 */
export function storyWordsFault(place, text) {
    const val2 = +place;
    const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.storyWordsFault(val2, ptr0, len0);
    let v3;
    if (ret[0] !== 0) {
        v3 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v3;
}

/**
 * Reads what a decoder needs of the video in `files`.
 * @param {CopyHost} files
 * @param {number} max_duration_secs
 * @returns {VideoSource}
 */
export function videoSource(files, max_duration_secs) {
    const ret = wasm.videoSource(files, max_duration_secs);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return VideoSource.__wrap(ret[0]);
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg_Error_208446807d0d1e30: function(arg0, arg1) {
            const ret = Error(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg___wbindgen_memory_17a1178bc3328ea3: function() {
            const ret = wasm.memory;
            return ret;
        },
        __wbg___wbindgen_throw_4c88d8bf264fd984: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_buffer_0eaa216bac6b8749: function(arg0) {
            const ret = arg0.buffer;
            return ret;
        },
        __wbg_colour_d0e818a27cd7fded: function(arg0, arg1) {
            const ret = arg1.colour;
            const ptr1 = passArray16ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_derivedobject_new: function(arg0) {
            const ret = DerivedObject.__wrap(arg0);
            return ret;
        },
        __wbg_description_0e0db4e0aa3ab86d: function(arg0, arg1) {
            const ret = arg1.description;
            const ptr1 = passArray8ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_getRandomValues_2dd18d196cda08aa: function() { return handleError(function (arg0, arg1) {
            globalThis.crypto.getRandomValues(getArrayU8FromWasm0(arg0, arg1));
        }, arguments); },
        __wbg_height_72ef168aa87b57bc: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_imageversion_new: function(arg0) {
            const ret = ImageVersion.__wrap(arg0);
            return ret;
        },
        __wbg_length_186163212ffe79c3: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_new_from_slice_b8daf545a41c6aa0: function(arg0, arg1) {
            const ret = new Uint8Array(getArrayU8FromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_new_with_byte_offset_and_length_3cd32055a417f095: function(arg0, arg1, arg2) {
            const ret = new Uint8Array(arg0, arg1 >>> 0, arg2 >>> 0);
            return ret;
        },
        __wbg_openerinfo_new: function(arg0) {
            const ret = OpenerInfo.__wrap(arg0);
            return ret;
        },
        __wbg_phrasefault_new: function(arg0) {
            const ret = PhraseFault.__wrap(arg0);
            return ret;
        },
        __wbg_postblock_new: function(arg0) {
            const ret = PostBlock.__wrap(arg0);
            return ret;
        },
        __wbg_prototypesetcall_13162965d1fe7aa3: function(arg0, arg1, arg2) {
            Uint8Array.prototype.set.call(getArrayU8FromWasm0(arg0, arg1), arg2);
        },
        __wbg_readSource_f8c1c06ce5348b19: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.readSource(arg1, arg2 >>> 0);
            return ret;
        }, arguments); },
        __wbg_sealedtoopener_new: function(arg0) {
            const ret = SealedToOpener.__wrap(arg0);
            return ret;
        },
        __wbg_sizes_79f49c26409c25bd: function(arg0, arg1) {
            const ret = arg1.sizes;
            const ptr1 = passArray32ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_sourceLength_6978c31453ddc54a: function(arg0) {
            const ret = arg0.sourceLength;
            return ret;
        },
        __wbg_sourceLength_bc471105347e3a43: function(arg0) {
            const ret = arg0.sourceLength;
            return ret;
        },
        __wbg_termspart_new: function(arg0) {
            const ret = TermsPart.__wrap(arg0);
            return ret;
        },
        __wbg_times_e8765b7a4c150c4a: function(arg0, arg1) {
            const ret = arg1.times;
            const ptr1 = passArrayF64ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_width_6568a17f572c31c4: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_writeCopy_664c4827cf11e48c: function() { return handleError(function (arg0, arg1, arg2) {
            arg0.writeCopy(getArrayU8FromWasm0(arg1, arg2));
        }, arguments); },
        __wbindgen_generic_0000000000000001: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            table.set(0, undefined);
            table.set(1024, undefined);
            table.set(1025, null);
            table.set(1026, true);
            table.set(1027, false);
        },
    };
    return {
        __proto__: null,
        "./ws_ffi_bg.js": import0,
    };
}

const ApprovedDeviceFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_approveddevice_free(ptr, 1));
const BackupKeysFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_backupkeys_free(ptr, 1));
const CleanFileFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_cleanfile_free(ptr, 1));
const CleanVideoFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_cleanvideo_free(ptr, 1));
const CollaborationTermsFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_collaborationterms_free(ptr, 1));
const DerivedObjectFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_derivedobject_free(ptr, 1));
const DraftFaultFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_draftfault_free(ptr, 1));
const ExportRequestFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_exportrequest_free(ptr, 1));
const HeldBackupKeyFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_heldbackupkey_free(ptr, 1));
const ImageVersionFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_imageversion_free(ptr, 1));
const MessengerKeysFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_messengerkeys_free(ptr, 1));
const NewDeviceFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_newdevice_free(ptr, 1));
const NewRecoveryConsentFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_newrecoveryconsent_free(ptr, 1));
const ObjectCheckFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_objectcheck_free(ptr, 1));
const OfferedDeviceFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_offereddevice_free(ptr, 1));
const OpenedAccountFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_openedaccount_free(ptr, 1));
const OpenerFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_opener_free(ptr, 1));
const OpenerEntryFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_openerentry_free(ptr, 1));
const OpenerInfoFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_openerinfo_free(ptr, 1));
const OpenerListFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_openerlist_free(ptr, 1));
const OrganisationKeyFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_organisationkey_free(ptr, 1));
const PhraseFaultFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_phrasefault_free(ptr, 1));
const PostBlockFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_postblock_free(ptr, 1));
const PostDraftFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_postdraft_free(ptr, 1));
const RecoveryFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_recovery_free(ptr, 1));
const RecoveryConsentFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_recoveryconsent_free(ptr, 1));
const RootKeyFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_rootkey_free(ptr, 1));
const ScannedCodeFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_scannedcode_free(ptr, 1));
const SealedToOpenerFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_sealedtoopener_free(ptr, 1));
const SessionFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_session_free(ptr, 1));
const ShownApprovalFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_shownapproval_free(ptr, 1));
const SignedCommentFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_signedcomment_free(ptr, 1));
const SignedManifestFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_signedmanifest_free(ptr, 1));
const SignedOpenerListFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_signedopenerlist_free(ptr, 1));
const SignedPostFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_signedpost_free(ptr, 1));
const SignedStatementFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_signedstatement_free(ptr, 1));
const SignedStoryFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_signedstory_free(ptr, 1));
const StaffKeyFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_staffkey_free(ptr, 1));
const StoryDraftFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_storydraft_free(ptr, 1));
const TermsPartFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_termspart_free(ptr, 1));
const UnconfirmedDeviceFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_unconfirmeddevice_free(ptr, 1));
const VerifiedCommentFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_verifiedcomment_free(ptr, 1));
const VerifiedFiguresFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_verifiedfigures_free(ptr, 1));
const VerifiedPostFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_verifiedpost_free(ptr, 1));
const VerifiedStoryFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_verifiedstory_free(ptr, 1));
const VerifiedTermsSignatureFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_verifiedtermssignature_free(ptr, 1));
const VideoSourceFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_videosource_free(ptr, 1));
const ViewerStateFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_viewerstate_free(ptr, 1));

function addToExternrefTable0(obj) {
    const idx = wasm.__externref_table_alloc();
    wasm.__wbindgen_externrefs.set(idx, obj);
    return idx;
}

function _assertClass(instance, klass) {
    if (!(instance instanceof klass)) {
        throw new Error(`expected instance of ${klass.name}`);
    }
}

function getArrayF64FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat64ArrayMemory0().subarray(ptr / 8, ptr / 8 + len);
}

function getArrayJsValueFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    const mem = getDataViewMemory0();
    const result = [];
    for (let i = ptr; i < ptr + 4 * len; i += 4) {
        result.push(wasm.__wbindgen_externrefs.get(mem.getUint32(i, true)));
    }
    wasm.__externref_drop_slice(ptr, len);
    return result;
}

function getArrayU16FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint16ArrayMemory0().subarray(ptr / 2, ptr / 2 + len);
}

function getArrayU32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

function getArrayU8FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint8ArrayMemory0().subarray(ptr / 1, ptr / 1 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
}

let cachedFloat64ArrayMemory0 = null;
function getFloat64ArrayMemory0() {
    if (cachedFloat64ArrayMemory0 === null || cachedFloat64ArrayMemory0.byteLength === 0) {
        cachedFloat64ArrayMemory0 = new Float64Array(wasm.memory.buffer);
    }
    return cachedFloat64ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let cachedUint16ArrayMemory0 = null;
function getUint16ArrayMemory0() {
    if (cachedUint16ArrayMemory0 === null || cachedUint16ArrayMemory0.byteLength === 0) {
        cachedUint16ArrayMemory0 = new Uint16Array(wasm.memory.buffer);
    }
    return cachedUint16ArrayMemory0;
}

let cachedUint32ArrayMemory0 = null;
function getUint32ArrayMemory0() {
    if (cachedUint32ArrayMemory0 === null || cachedUint32ArrayMemory0.byteLength === 0) {
        cachedUint32ArrayMemory0 = new Uint32Array(wasm.memory.buffer);
    }
    return cachedUint32ArrayMemory0;
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        const idx = addToExternrefTable0(e);
        wasm.__wbindgen_exn_store(idx);
    }
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function passArray16ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 2, 2) >>> 0;
    getUint16ArrayMemory0().set(arg, ptr / 2);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArray32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getUint32ArrayMemory0().set(arg, ptr / 4);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF64ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 8, 8) >>> 0;
    getFloat64ArrayMemory0().set(arg, ptr / 8);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayJsValueToWasm0(array, malloc) {
    const ptr = malloc(array.length * 4, 4) >>> 0;
    for (let i = 0; i < array.length; i++) {
        const add = addToExternrefTable0(array[i]);
        getDataViewMemory0().setUint32(ptr + 4 * i, add, true);
    }
    WASM_VECTOR_LEN = array.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(bytes) {
    numBytesDecoded += bytes.length;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
        cachedTextDecoder.decode();
        numBytesDecoded = bytes.length;
    }
    return cachedTextDecoder.decode(bytes);
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedFloat64ArrayMemory0 = null;
    cachedUint16ArrayMemory0 = null;
    cachedUint32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

let __wbg_init_promise;
async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;
    if (__wbg_init_promise === undefined) {
        __wbg_init_promise = __wbg_init_once(module_or_path);
        __wbg_init_promise.catch(() => { __wbg_init_promise = undefined; });
    }
    return __wbg_init_promise;
}

async function __wbg_init_once(module_or_path) {

    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }


    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
