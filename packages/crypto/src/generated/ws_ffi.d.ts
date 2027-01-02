/* tslint:disable */
/* eslint-disable */

/** The pictures that an encoder made of a video, which lie behind it in `CopyHost`. */
export interface EncodedVideo {
    readonly sourceLength: number;
    /** The `description` of the encoder's `decoderConfig`. */
    readonly description: Uint8Array;
    readonly width: number;
    readonly height: number;
    /** The codes of primaries, transfer and matrix, and 1 for the full range. Empty if not known. */
    readonly colour: Uint16Array;
    readonly sizes: Uint32Array;
    /** When each is shown, in microseconds. */
    readonly times: Float64Array;
}



/** The two files of a clean copy. A method that throws has failed. */
export interface CopyHost {
    readonly sourceLength: number;
    readSource(offset: number, length: number): Uint8Array;
    /** `piece` is a view into the memory of the module, valid during the call. */
    writeCopy(piece: Uint8Array): void;
}



/**
 * A new device that somebody let in.
 */
export class ApprovedDevice {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The account id.
     */
    account(): Uint8Array;
    /**
     * The certificate of the device key.
     */
    certificate(): Uint8Array;
    /**
     * The encoded root key.
     */
    rootKey(): Uint8Array;
    /**
     * The session of the device.
     */
    session(): Session;
}

/**
 * The backup keys that somebody with the root key has in hand.
 */
export class BackupKeys {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Opens the index of a backup.
     */
    open(sealed: Uint8Array | number[], device_key: Uint8Array | number[], now: number): Uint8Array;
    /**
     * Seals the index of a backup to another key.
     */
    reseal(sealed: Uint8Array | number[], device_key: Uint8Array | number[], now: number, backup_key: Uint8Array | number[]): Uint8Array;
    /**
     * All of them, sealed for the next root key.
     */
    sealFor(new_root_key: RootKey): Uint8Array;
}

/**
 * A clean copy.
 */
export class CleanFile {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The content id of the copy in hex.
     */
    readonly contentIdText: string;
    /**
     * How long it plays, in milliseconds.
     */
    readonly durationMillis: number;
    /**
     * Its size in bytes.
     */
    readonly size: number;
}

/**
 * The clean copy of a video.
 */
export class CleanVideo {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The file.
     */
    readonly file: CleanFile;
    /**
     * Whether it has sound.
     */
    readonly hasSound: boolean;
    /**
     * The height of the picture after its rotation.
     */
    readonly height: number;
    /**
     * Whether it holds pictures from before the start a trim gave it.
     */
    readonly hiddenStart: boolean;
    /**
     * The width of the picture after its rotation.
     */
    readonly width: number;
}

/**
 * One version of the terms of a collaboration.
 */
export class CollaborationTerms {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * What else they agree on.
     */
    readonly agreed: string;
    /**
     * In how many days the other side answers a draft.
     */
    readonly answerDays: number;
    /**
     * How often it may ask for changes.
     */
    readonly changeRounds: number;
    /**
     * The commission in hundredths of a percent, there with `payer`.
     */
    readonly commissionRate: number | undefined;
    /**
     * The account id of the first side in hex.
     */
    readonly firstText: string;
    /**
     * The last day on which a month of a partnership begins, if it has one.
     */
    readonly lastStart: number | undefined;
    /**
     * What each month of a partnership costs in euro cents.
     */
    readonly monthlyFee: number | undefined;
    /**
     * The number of this version.
     */
    readonly number: number;
    /**
     * The side that owns the project, 1 or 2.
     */
    readonly owner: number;
    /**
     * The parts, in order.
     */
    readonly parts: TermsPart[];
    /**
     * The side that pays for the parts with a price, 1 or 2, if one has one,
     * or for each month of a partnership.
     */
    readonly payer: number | undefined;
    /**
     * How many days a part that is a post stays public at least, from its
     * publication. It says nothing about a story.
     */
    readonly publicDays: number;
    /**
     * The id of the request in hex.
     */
    readonly requestText: string;
    /**
     * The account id of the second side in hex.
     */
    readonly secondText: string;
    /**
     * Whether the side that delivers a part shares its figures.
     */
    readonly sharesFigures: boolean;
    /**
     * The terms id in hex.
     */
    readonly termsIdText: string;
    /**
     * The title.
     */
    readonly title: string;
}

/**
 * An object a player may load.
 */
export class DerivedObject {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The content id in hex.
     */
    readonly contentId: string;
    /**
     * The provider ids, in hex.
     */
    readonly locations: string[];
    /**
     * Whether it is a playlist, and no segment.
     */
    readonly playlist: boolean;
    /**
     * The size in bytes.
     */
    readonly size: number;
}

/**
 * Why a draft cannot be published.
 */
export class DraftFault {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The index of the block at fault, if one is.
     */
    readonly block: number | undefined;
    /**
     * The error code.
     */
    readonly code: string;
}

/**
 * The key pair of one account export.
 */
export class ExportRequest {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The body of `POST /identity/accounts/{account}/export`.
     */
    body(): string;
    /**
     * A new key pair for the export of `account` from the hub
     * `hub_root_key`.
     */
    static generate(account: Uint8Array | number[], hub_root_key: Uint8Array | number[]): ExportRequest;
    /**
     * Opens the hub's whole answer once and returns the bundle.
     *
     * The answer arrives as an owned buffer, which is wiped before the
     * call returns. The bundle goes out as a new JavaScript array, and
     * its Rust buffer is wiped: a `Vec<u8>` returned through the glue
     * would be freed without that.
     */
    open(signature: string, sealed: Uint8Array | number[], verification_time: number): Uint8Array;
}

/**
 * The backup key of an account.
 */
export class HeldBackupKey {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The encoded key.
     */
    readonly key: Uint8Array;
    /**
     * The number of its statement.
     */
    readonly number: number;
}

/**
 * A smaller version of an image.
 */
export class ImageVersion {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The content id in hex.
     */
    readonly contentId: string;
    /**
     * The height in pixels.
     */
    readonly height: number;
    /**
     * The provider ids, in hex.
     */
    readonly locations: string[];
    /**
     * The media type code.
     */
    readonly mediaType: number;
    /**
     * The content id of the original in hex.
     */
    readonly original: string;
    /**
     * The size in bytes.
     */
    readonly size: number;
    /**
     * The width in pixels.
     */
    readonly width: number;
}

/**
 * The keys of the messenger. They stay in the memory of this module until
 * `free` wipes them.
 */
export class MessengerKeys {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * A view of the keys, not a copy: the other module copies them from here
     * straight into its own memory. It is good until the next call into this
     * module.
     */
    view(): Uint8Array;
}

/**
 * A device that wants in.
 */
export class NewDevice {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The name of the box.
     */
    boxName(): string;
    /**
     * The text of the code.
     */
    code(): string;
    /**
     * The six digits.
     */
    digits(nonce: Uint8Array | number[]): string;
    /**
     * The first message for the box.
     */
    offer(): Uint8Array;
    /**
     * Opens the last message in the box.
     */
    openAnswer(answer: Uint8Array | number[], system_time: number): ApprovedDevice;
    /**
     * A new device that scanned the code of one that is signed in.
     */
    static scan(code: string, hub_root_key: Uint8Array | number[]): NewDevice;
    /**
     * A new device that shows the code itself.
     */
    static show(hub_root_key: Uint8Array | number[]): NewDevice;
}

/**
 * A new consent.
 */
export class NewRecoveryConsent {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The envelope.
     */
    readonly envelope: Uint8Array;
    /**
     * The salt, for the hub.
     */
    readonly salt: Uint8Array | undefined;
}

/**
 * Checks downloaded bytes against a content id and size.
 */
export class ObjectCheck {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Checks the size and hash of everything fed.
     */
    finish(): void;
    /**
     * A check for the object `content_id` of `size` bytes.
     */
    constructor(content_id: Uint8Array | number[], size: number);
    /**
     * Adds the next piece.
     */
    update(data: Uint8Array | number[]): void;
    /**
     * Bytes accepted so far.
     */
    readonly received: number;
}

/**
 * The new device that stands before the person.
 */
export class OfferedDevice {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The last message for the box.
     */
    approve(root_key: RootKey, account: Uint8Array | number[], issued_at: number): Uint8Array;
    /**
     * The device that shows `code`.
     */
    static fromCode(code: string, offer: Uint8Array | number[], hub_root_key: Uint8Array | number[]): OfferedDevice;
}

/**
 * An account that an opener opened.
 */
export class OpenedAccount {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The account id.
     */
    account(): Uint8Array;
    /**
     * The openers of the account.
     */
    openers(): OpenerList;
    /**
     * The root key.
     */
    rootKey(): RootKey;
}

/**
 * What the holder of a passkey or a key file has in hand.
 */
export class Opener {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The entry of this opener for the list of `account`.
     */
    entry(account: Uint8Array | number[], hub_root_key: Uint8Array | number[], root_key: Uint8Array | number[], credential_id: Uint8Array | number[] | null | undefined, name: string, made_at: number): OpenerEntry;
    /**
     * The opener with these 32 secret bytes.
     */
    static fromSecret(secret: Uint8Array | number[]): Opener;
    /**
     * The hash of the public key.
     */
    id(): Uint8Array;
    /**
     * Opens the copy of the root secret on a device that knows the account.
     */
    openShare(account: Uint8Array | number[], root_key: Uint8Array | number[], share: Uint8Array | number[]): RootKey;
}

/**
 * An opener that is to come into the list.
 */
export class OpenerEntry {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * What the person reads of it.
     */
    info(): OpenerInfo;
}

/**
 * An opener as the person reads it in the list.
 */
export class OpenerInfo {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The credential id of a passkey.
     */
    readonly credentialId: Uint8Array | undefined;
    /**
     * The hash of the public key.
     */
    readonly id: Uint8Array;
    /**
     * The day on which it was made, in days since 1970.
     */
    readonly madeOn: number;
    /**
     * The name.
     */
    readonly name: string;
}

/**
 * The verified list of an account's openers, or that it has none yet.
 */
export class OpenerList {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The envelope.
     */
    envelope(): Uint8Array | undefined;
    /**
     * The list of an account that has none yet.
     */
    static none(account: Uint8Array | number[], hub_root_key: Uint8Array | number[]): OpenerList;
    /**
     * The openers.
     */
    openers(): OpenerInfo[];
}

/**
 * The root key or the voice key of an organisation.
 */
export class OrganisationKey {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * A new root key for `organisation`.
     */
    static generateRoot(organisation: Uint8Array | number[]): OrganisationKey;
    /**
     * A new voice key for `organisation`.
     */
    static generateVoice(organisation: Uint8Array | number[]): OrganisationKey;
    /**
     * The key id.
     */
    keyId(): Uint8Array;
    /**
     * The root key.
     */
    rootKey(): RootKey;
    /**
     * A session of the organisation on the hub of `device`.
     */
    session(device: Session): Session;
    /**
     * The key as a share for the device itself.
     */
    shareWithSelf(device: Session): Uint8Array;
    /**
     * The key as a share for one device of `account`.
     */
    shareWith(viewer: ViewerState, account: Uint8Array | number[], standing: Uint8Array | number[], receiving_key: Uint8Array | number[], system_time: number): Uint8Array;
    /**
     * The encoded verifying key.
     */
    verifyingKey(): Uint8Array;
}

/**
 * Why a text is not a recovery phrase.
 */
export class PhraseFault {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * `wrong_word`, `wrong_count` or `wrong_checksum`.
     */
    readonly kind: string;
    /**
     * Where the first wrong word stands, from 1.
     */
    readonly position: number | undefined;
}

/**
 * One block of a verified post.
 */
export class PostBlock {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The alt text of an image.
     */
    readonly altText: string | undefined;
    /**
     * The aspect ratio code of an image.
     */
    readonly aspectRatio: number | undefined;
    /**
     * How long a video or a recording plays, in milliseconds.
     */
    readonly durationMs: number | undefined;
    /**
     * The height a video is shown at.
     */
    readonly height: number | undefined;
    /**
     * The provider ids of an image's original, in hex.
     */
    readonly imageLocations: string[];
    /**
     * The media type code of an image's original.
     */
    readonly imageMediaType: number | undefined;
    /**
     * The content id of an image's original.
     */
    readonly imageOriginal: string | undefined;
    /**
     * The size in bytes of an image's original.
     */
    readonly imageSize: number | undefined;
    /**
     * `"text"`, `"image"`, `"video"`, `"audio"` or `"unsupported"`.
     */
    readonly kind: string;
    /**
     * The content id of the original of a video or a recording.
     */
    readonly recordingOriginal: string | undefined;
    /**
     * The size in bytes of the original of a video or a recording.
     */
    readonly recordingSize: number | undefined;
    /**
     * The text of a text block.
     */
    readonly text: string | undefined;
    /**
     * The title of a recording.
     */
    readonly title: string | undefined;
    /**
     * The block type code.
     */
    readonly typeCode: number;
    /**
     * The width a video is shown at.
     */
    readonly width: number | undefined;
}

/**
 * What a person means to publish.
 */
export class PostDraft {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Adds an image block.
     */
    addImage(content_id: Uint8Array | number[], size: number, media_type: number, width: number, height: number, aspect_ratio: number, alt_text: string): void;
    /**
     * Adds an audio block, whose cover is given by its content id or not
     * at all.
     */
    addSound(content_id: Uint8Array | number[], size: number, duration_millis: number, title: string, cover: Uint8Array | number[] | null | undefined, cover_size: number, cover_alt_text: string): void;
    /**
     * Adds a text block.
     */
    addText(text: string): void;
    /**
     * Adds a video block with its poster.
     */
    addVideo(content_id: Uint8Array | number[], size: number, width: number, height: number, duration_millis: number, alt_text: string, poster: Uint8Array | number[], poster_size: number): void;
    /**
     * An empty draft with the language `language`, and the
     * paid-partnership label if `paid_partnership`.
     */
    constructor(language: string | null | undefined, paid_partnership: boolean);
}

/**
 * The way back of a person that this device has not taken yet.
 */
export class Recovery {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * When it took over.
     */
    recoveredAt(): number;
    /**
     * The root key that took over.
     */
    rootKey(): Uint8Array;
}

/**
 * What the root key of an account says of its mail address.
 */
export class RecoveryConsent {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The envelope.
     */
    envelope(): Uint8Array | undefined;
    /**
     * Whether the account has an address.
     */
    hasAddress(): boolean;
    /**
     * Whether it is about `address`.
     */
    isFor(address: string, salt: Uint8Array | number[]): boolean;
    /**
     * Of an account that never signed one.
     */
    static none(account: Uint8Array | number[], hub_root_key: Uint8Array | number[]): RecoveryConsent;
    /**
     * Whether the way back is open.
     */
    wayBack(): boolean;
}

/**
 * An account root key.
 */
export class RootKey {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The public half of the backup key pair.
     */
    backupKey(): Uint8Array;
    /**
     * The backup keys of the account, with the earlier ones that the hub keeps.
     */
    backupKeys(account: Uint8Array | number[], earlier?: Uint8Array | number[] | null): BackupKeys;
    /**
     * Signs a device certificate.
     */
    certifyDevice(account: Uint8Array | number[], device_key: Uint8Array | number[], issued_at: number): Uint8Array;
    /**
     * Signs a root key change to `new_root_key`.
     */
    change(account: Uint8Array | number[], hub_root_key: Uint8Array | number[], new_root_key: RootKey, previous_change: Uint8Array | number[] | null | undefined, keep: Uint8Array[], end: Uint8Array[], signed_at: number): Uint8Array;
    /**
     * Signs an account deletion.
     */
    deleteAccount(account: Uint8Array | number[], hub_root_key: Uint8Array | number[], signed_at: number): SignedStatement;
    /**
     * The stored form of the secret key.
     */
    exportForDeviceStorage(): Uint8Array;
    /**
     * The root key of a recovery phrase. Throws the [`PhraseFault`]. The
     * buffer is wiped.
     */
    static fromPhrase(phrase: string): RootKey;
    /**
     * Generates a new root key.
     */
    static generate(): RootKey;
    /**
     * The key id.
     */
    keyId(): Uint8Array;
    /**
     * Opens the index of a backup.
     */
    openBackup(sealed: Uint8Array | number[], device_key: Uint8Array | number[], account: Uint8Array | number[], now: number): Uint8Array;
    /**
     * The recovery phrase, in ASCII. Bytes, because the glue would free a
     * returned string without wiping it.
     */
    phrase(): Uint8Array;
    /**
     * Signs that this root key takes over with the consent of the lost one.
     */
    recover(account: Uint8Array | number[], hub_root_key: Uint8Array | number[], old_root_key: Uint8Array | number[], previous_change: Uint8Array | number[] | null | undefined, end: Uint8Array[], consent: Uint8Array | number[], signed_at: number): Uint8Array;
    /**
     * Signs that this root key takes the place of the lost `old_root_key`.
     */
    replaceLost(account: Uint8Array | number[], hub_root_key: Uint8Array | number[], old_root_key: Uint8Array | number[], previous_change: Uint8Array | number[] | null | undefined, keep: Uint8Array[], end: Uint8Array[], signed_at: number): Uint8Array;
    /**
     * Seals the index of a backup to the key of another phrase.
     */
    resealBackup(sealed: Uint8Array | number[], device_key: Uint8Array | number[], account: Uint8Array | number[], now: number, backup_key: Uint8Array | number[]): Uint8Array;
    /**
     * The body of `POST /identity/reservations`.
     */
    reservationBody(): string;
    /**
     * Loads a root key from its stored form. The buffer is wiped.
     */
    static restore(stored: Uint8Array | number[]): RootKey;
    /**
     * Signs a device revocation.
     */
    revokeDevice(account: Uint8Array | number[], device_key_id: Uint8Array | number[], signed_at: number): SignedStatement;
    /**
     * Signs the backup key statement.
     */
    signBackupKey(account: Uint8Array | number[], number: number, signed_at: number): SignedStatement;
    /**
     * As `signOpeners`, and adds `opener`.
     */
    signOpenersWith(before: OpenerList, keep: Uint8Array[], opener: OpenerEntry, signed_at: number): SignedOpenerList;
    /**
     * Signs the list that follows `before`, with the openers that `keep`
     * names.
     */
    signOpeners(before: OpenerList, keep: Uint8Array[], signed_at: number): SignedOpenerList;
    /**
     * Signs which address the account has, after `before`.
     */
    signRecoveryConsent(before: RecoveryConsent, address: string | null | undefined, way_back: boolean, signed_at: number): NewRecoveryConsent;
    /**
     * The encoded verifying key.
     */
    verifyingKey(): Uint8Array;
}

/**
 * What a scanned code says.
 */
export class ScannedCode {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The name of the box.
     */
    readonly boxName: string;
    /**
     * Whether a new device shows the code.
     */
    readonly shownByNewDevice: boolean;
}

/**
 * The copy of the root secret for one opener.
 */
export class SealedToOpener {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The hash of the opener's public key.
     */
    readonly id: Uint8Array;
    /**
     * The copy.
     */
    readonly share: Uint8Array;
}

/**
 * A device key fixed to one account and hub.
 */
export class Session {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The account id in hex.
     */
    accountText(): string;
    /**
     * The account id.
     */
    account(): Uint8Array;
    /**
     * The body of `POST /identity/accounts/{account}/certificates`.
     */
    addDeviceBody(certificate: Uint8Array | number[], root_key: Uint8Array | number[], device_time: number): string;
    /**
     * The audience.
     */
    audience(): Uint8Array;
    /**
     * The body of `POST /identity/accounts`.
     */
    createAccountBody(certificate: Uint8Array | number[], root_key: Uint8Array | number[], device_time: number): string;
    /**
     * The key id of the device key.
     */
    deviceKeyId(): Uint8Array;
    /**
     * The encoded device verifying key.
     */
    deviceKey(): Uint8Array;
    /**
     * The stored form of the session.
     */
    exportForDeviceStorage(): Uint8Array;
    /**
     * Generates a device key for `account` on the hub `hub_root_key`.
     */
    static generate(account: Uint8Array | number[], hub_root_key: Uint8Array | number[]): Session;
    /**
     * Whether the session signed out.
     */
    isSignedOut(): boolean;
    /**
     * The keys of the messenger, with a new MLS identity for a `new` state.
     */
    messengerKeys(_new: boolean, now: bigint): MessengerKeys;
    /**
     * Opens a share of a key of `organisation`.
     */
    openShare(organisation: Uint8Array | number[], expected: Uint8Array | number[], share: Uint8Array | number[]): OrganisationKey;
    /**
     * The receiving key envelope of the device.
     */
    receivingKey(issued_at: number): Uint8Array;
    /**
     * Asks the other devices of the account to add `opener`.
     */
    requestOpener(opener: OpenerEntry, signed_at: number): Uint8Array;
    /**
     * Loads a session from its stored form. The buffer is wiped.
     *
     * The public hub key comes first. The generated glue copies the
     * arguments into WebAssembly memory in order and frees the copies
     * without wiping them if a later conversion throws, so the secret is
     * the last argument it copies.
     */
    static restore(hub_root_key: Uint8Array | number[], stored: Uint8Array | number[]): Session;
    /**
     * Signs the index of a backup and seals it.
     */
    sealBackup(payload: Uint8Array | number[], backup_key: Uint8Array | number[]): Uint8Array;
    /**
     * Signs a comment on a post.
     */
    signComment(post_id: Uint8Array | number[], text: string, language: string | null | undefined, created_at: number): SignedComment;
    /**
     * Signs an image story that names the manifest and its original.
     */
    signImageStory(content_id: Uint8Array | number[], size: number, media_type: number, width: number, height: number, aspect_ratio: number, alt_text: string, manifest: Uint8Array | number[], draft: StoryDraft, created_at: number): SignedStory;
    /**
     * Signs the media manifest of the draft's originals at `provider`.
     */
    signManifest(draft: PostDraft, provider: Uint8Array | number[], created_at: number): SignedManifest;
    /**
     * Signs out and drops the device key.
     */
    signOut(device_time: number): SignedStatement;
    /**
     * Signs the post of a draft, naming `manifest` if it has images.
     */
    signPost(draft: PostDraft, manifest: Uint8Array | number[] | null | undefined, created_at: number): SignedPost;
    /**
     * The value of the `Whitespace-Signature` header for one request.
     */
    signRequest(method: string, path: string, query: string, body: Uint8Array | number[], device_time: number): string;
    /**
     * Signs the media manifest of one original for an image story.
     */
    signStoryManifest(content_id: Uint8Array | number[], size: number, media_type: number, width: number, height: number, aspect_ratio: number, alt_text: string, provider: Uint8Array | number[], created_at: number): SignedManifest;
    /**
     * Signs a text story.
     */
    signStory(text: string, draft: StoryDraft, created_at: number): SignedStory;
    /**
     * Signs the terms of a collaboration for a side, 1 or 2.
     */
    signTerms(terms: Uint8Array | number[], side: number, signed_at: number): Uint8Array;
    /**
     * Signs the media manifest of a video story. The draft holds the video
     * alone.
     */
    signVideoStoryManifest(draft: PostDraft, provider: Uint8Array | number[], created_at: number): SignedManifest;
    /**
     * Signs a video story that names the manifest. `content` holds the video
     * alone.
     */
    signVideoStory(content: PostDraft, manifest: Uint8Array | number[], draft: StoryDraft, created_at: number): SignedStory;
}

/**
 * A device that is signed in and shows the code itself.
 */
export class ShownApproval {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The name of the box.
     */
    boxName(): string;
    /**
     * The text of the code.
     */
    code(): string;
    /**
     * Makes a code.
     */
    static show(hub_root_key: Uint8Array | number[], system_time: number): ShownApproval;
    /**
     * Takes the first message in the box, once.
     */
    takeOffer(offer: Uint8Array | number[], system_time: number): UnconfirmedDevice;
}

/**
 * A signed comment.
 */
export class SignedComment {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The JSON body.
     */
    readonly body: string;
    /**
     * The comment id in hex.
     */
    readonly commentIdText: string;
    /**
     * The comment id, 33 bytes.
     */
    readonly commentId: Uint8Array;
    /**
     * The envelope.
     */
    readonly envelope: Uint8Array;
}

/**
 * A signed media manifest.
 */
export class SignedManifest {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The JSON body.
     */
    readonly body: string;
    /**
     * The envelope.
     */
    readonly envelope: Uint8Array;
    /**
     * The manifest id in hex.
     */
    readonly manifestIdText: string;
    /**
     * The manifest id, 33 bytes.
     */
    readonly manifestId: Uint8Array;
}

/**
 * A new list, with the copies that the hub does not have yet.
 */
export class SignedOpenerList {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The envelope of the list.
     */
    readonly envelope: Uint8Array;
    /**
     * The copies.
     */
    readonly shares: SealedToOpener[];
}

/**
 * A signed post.
 */
export class SignedPost {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The JSON body.
     */
    readonly body: string;
    /**
     * The envelope.
     */
    readonly envelope: Uint8Array;
    /**
     * The post id in hex.
     */
    readonly postIdText: string;
    /**
     * The post id, 33 bytes.
     */
    readonly postId: Uint8Array;
}

/**
 * An envelope and the JSON body that carries it.
 */
export class SignedStatement {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The JSON body.
     */
    readonly body: string;
    /**
     * The envelope.
     */
    readonly envelope: Uint8Array;
}

/**
 * A signed story.
 */
export class SignedStory {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The JSON body.
     */
    readonly body: string;
    /**
     * The envelope.
     */
    readonly envelope: Uint8Array;
    /**
     * The story id in hex.
     */
    readonly storyIdText: string;
    /**
     * The story id, 33 bytes.
     */
    readonly storyId: Uint8Array;
}

/**
 * A staff key.
 */
export class StaffKey {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The stored form of the secret key.
     */
    exportForDeviceStorage(): Uint8Array;
    /**
     * Generates a new staff key.
     */
    static generate(): StaffKey;
    /**
     * The key id.
     */
    keyId(): Uint8Array;
    /**
     * Loads a staff key from its stored form. The buffer is wiped.
     */
    static restore(stored: Uint8Array | number[]): StaffKey;
    /**
     * The value of the `Whitespace-Signature` header for one staff request.
     */
    signRequest(hub_root_key: Uint8Array | number[], staff: Uint8Array | number[], method: string, path: string, query: string, body: Uint8Array | number[], device_time: number): string;
    /**
     * The encoded verifying key in base64url.
     */
    verifyingKeyText(): string;
}

/**
 * What a person adds to a story beside its content.
 */
export class StoryDraft {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * A draft with the language `language`, and the paid-partnership label if
     * `paid_partnership`.
     */
    constructor(language: string | null | undefined, paid_partnership: boolean);
    /**
     * Makes it the draft of a part of a collaboration.
     */
    setForApproval(): void;
    /**
     * Mentions an account, 16 bytes.
     */
    setMention(account: Uint8Array | number[]): void;
    /**
     * Puts words on the picture.
     */
    setWords(place: number, text: string): void;
}

/**
 * One part of the terms.
 */
export class TermsPart {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The side that delivers it, 1 or 2.
     */
    readonly by: number;
    /**
     * 1 for a post, 2 for a story.
     */
    readonly kind: number;
    /**
     * The last day on which it goes live, in days since 1970-01-01.
     */
    readonly lastDay: number;
    /**
     * Its price in euro cents, if it has one.
     */
    readonly price: number | undefined;
    /**
     * What it shows.
     */
    readonly shows: string;
}

/**
 * The one device that answered to a shown code.
 */
export class UnconfirmedDevice {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The device before the person.
     */
    confirm(digits: string): OfferedDevice;
    /**
     * The second message for the box.
     */
    nonce(): Uint8Array;
}

/**
 * A verified comment, with its times checked by [`number`].
 */
export class VerifiedComment {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The writer's account id in hex.
     */
    readonly accountText: string;
    /**
     * The comment id in hex.
     */
    readonly commentIdText: string;
    /**
     * When the writer's device says it made the comment.
     */
    readonly createdAt: number;
    /**
     * The language tag, if any.
     */
    readonly language: string | undefined;
    /**
     * The post id in hex.
     */
    readonly postIdText: string;
    /**
     * When the hub first received the comment, from its record.
     */
    readonly receivedAt: number | undefined;
    /**
     * The key id of the signing device key.
     */
    readonly signerKeyId: Uint8Array;
    /**
     * The text.
     */
    readonly text: string;
}

/**
 * The verified likes and views of a part, each checked by [`number`].
 */
export class VerifiedFigures {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * How many accounts liked it.
     */
    readonly likes: number;
    /**
     * When the hub took both numbers, by its clock.
     */
    readonly takenAt: number;
    /**
     * How often it was viewed.
     */
    readonly views: number;
}

/**
 * A verified post, with its times checked by [`number`].
 */
export class VerifiedPost {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The creator's account id in hex.
     */
    readonly accountText: string;
    /**
     * The creator's account id.
     */
    readonly account: Uint8Array;
    /**
     * The blocks, in order.
     */
    readonly blocks: PostBlock[];
    /**
     * When the creator's device says it made the post.
     */
    readonly createdAt: number;
    /**
     * The language tag, if any.
     */
    readonly language: string | undefined;
    /**
     * The manifest id of a post with media, in hex.
     */
    readonly manifestIdText: string | undefined;
    /**
     * Whether the post carries the paid-partnership label.
     */
    readonly paidPartnership: boolean;
    /**
     * The post id in hex.
     */
    readonly postIdText: string;
    /**
     * The post id, 33 bytes.
     */
    readonly postId: Uint8Array;
    /**
     * When the hub published the post.
     */
    readonly publishedAt: number;
    /**
     * When the hub first received the post.
     */
    readonly receivedAt: number;
    /**
     * The key id of the signing device key.
     */
    readonly signerKeyId: Uint8Array;
}

/**
 * A verified story, with its times checked by [`number`].
 */
export class VerifiedStory {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The creator's account id in hex.
     */
    readonly accountText: string;
    /**
     * The alt text of an image story.
     */
    readonly altText: string | undefined;
    /**
     * The aspect ratio code of an image story.
     */
    readonly aspectRatio: number | undefined;
    /**
     * When the creator's device says it made the story.
     */
    readonly createdAt: number;
    /**
     * When the story ends.
     */
    readonly expiresAt: number;
    /**
     * Whether the story was signed with a mention.
     */
    readonly hasMention: boolean;
    /**
     * The provider ids of an image story's original, hex.
     */
    readonly imageLocations: string[];
    /**
     * The media type code of an image story's original.
     */
    readonly imageMediaType: number | undefined;
    /**
     * The content id of an image story's original, hex.
     */
    readonly imageOriginal: string | undefined;
    /**
     * The size in bytes of an image story's original.
     */
    readonly imageSize: number | undefined;
    /**
     * `"text"`, `"image"` or `"video"`.
     */
    readonly kind: string;
    /**
     * The language tag, if any.
     */
    readonly language: string | undefined;
    /**
     * The manifest id of an image story, hex.
     */
    readonly manifestIdText: string | undefined;
    /**
     * The account the story mentions, hex, if the opening opened it.
     */
    readonly mentionedText: string | undefined;
    /**
     * Whether the story carries the paid-partnership label.
     */
    readonly paidPartnership: boolean;
    /**
     * When the hub published the story, from its record.
     */
    readonly publishedAt: number;
    /**
     * When the hub received the story, from its record.
     */
    readonly receivedAt: number;
    /**
     * The story id in hex.
     */
    readonly storyIdText: string;
    /**
     * The text of a text story, empty for another.
     */
    readonly text: string;
    /**
     * The video of a video story, as a block of a post.
     */
    readonly video: PostBlock | undefined;
    /**
     * The place of the words on the picture, if there are any.
     */
    readonly wordsPlace: number | undefined;
    /**
     * The words on the picture, if there are any.
     */
    readonly wordsText: string | undefined;
}

/**
 * A verified signature under the terms, with its time checked by [`number`].
 */
export class VerifiedTermsSignature {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Whether the person is the side. It does not say whether the side is
     * an organisation.
     */
    readonly forItself: boolean;
    /**
     * When the device of the person says it signed.
     */
    readonly signedAt: number;
}

/**
 * What a decoder needs of a video that no clean copy can hold. The lists have
 * one entry for each picture, in the order of decoding.
 */
export class VideoSource {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The codec, as `VideoDecoderConfig` takes it.
     */
    readonly codec: string;
    /**
     * The colours that the file states beside the pictures, as in `EncodedVideo`.
     */
    readonly colour: Uint16Array;
    /**
     * Whether a colour has more than 8 bits.
     */
    readonly deep: boolean;
    /**
     * The `description` of a `VideoDecoderConfig`.
     */
    readonly description: Uint8Array;
    /**
     * The height, as the width.
     */
    readonly height: number;
    /**
     * 1 for each where decoding can start, and 0 for the others.
     */
    readonly keys: Uint8Array;
    /**
     * How long it plays, in microseconds.
     */
    readonly micros: number;
    /**
     * Whether a player turns the picture onto its side.
     */
    readonly onItsSide: boolean;
    /**
     * Where each picture starts in the file.
     */
    readonly places: Float64Array;
    /**
     * How many bytes each has.
     */
    readonly sizes: Uint32Array;
    /**
     * When each is shown, in microseconds. Below 0 for one that only others need.
     */
    readonly times: Float64Array;
    /**
     * The width that shows, before the picture is turned.
     */
    readonly width: number;
}

/**
 * The directory state of one viewer.
 */
export class ViewerState {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Adds a hub key certificate.
     */
    addHubKeyCertificate(envelope: Uint8Array | number[], system_time: number): void;
    /**
     * Verifies a backup key statement.
     */
    backupKey(account: Uint8Array | number[], statement: Uint8Array | number[], held: Uint8Array | number[] | null | undefined, system_time: number): HeldBackupKey;
    /**
     * The directory time floor.
     */
    clockFloor(): number;
    /**
     * The stored form of the state.
     */
    exportForDeviceStorage(): Uint8Array;
    /**
     * The verified standings of the device keys of `account`, in JSON.
     */
    keyStandings(account: Uint8Array | number[], standings: Uint8Array[], now: bigint): string;
    /**
     * Whether the state knows a revocation of the device key.
     */
    knowsRevocation(account: Uint8Array | number[], device_key_id: Uint8Array | number[]): boolean;
    /**
     * When the last replacement of a lost root key was signed, if any.
     */
    lostKeyReplacedAt(account: Uint8Array | number[]): number | undefined;
    /**
     * A new state for the hub `hub_root_key`.
     */
    constructor(hub_root_key: Uint8Array | number[]);
    /**
     * Pins the account's own root key.
     */
    pinOwnRootKey(account: Uint8Array | number[], root_key: Uint8Array | number[]): void;
    /**
     * Pins the root key of an organisation that replaced a lost one, if it
     * is `agreed`.
     */
    pinReplacedRootKey(account: Uint8Array | number[], envelope: Uint8Array | number[], changes: Uint8Array[], agreed: Uint8Array | number[], system_time: number): number;
    /**
     * Pins a root key from a root key statement and the root key changes
     * served with it.
     */
    pinRootKey(account: Uint8Array | number[], envelope: Uint8Array | number[], changes: Uint8Array[], system_time: number): number;
    /**
     * The pinned root key of `account`, if any.
     */
    pinnedRootKey(account: Uint8Array | number[]): Uint8Array | undefined;
    /**
     * When the last way back in the pin was signed.
     */
    recoveredAt(account: Uint8Array | number[]): number | undefined;
    /**
     * The way back of `account` in what the hub served. Pins nothing.
     */
    recovery(account: Uint8Array | number[], envelope: Uint8Array | number[], changes: Uint8Array[], system_time: number): Recovery | undefined;
    /**
     * Loads a stored state. A state that restores in the Rust core must
     * also have a floor at or below [`MAX_TIME`] to restore through this
     * adapter; a higher floor fails with
     * [`InvalidInput`](ErrorCode::InvalidInput).
     */
    static restore(hub_root_key: Uint8Array | number[], stored: Uint8Array | number[], system_time: number): ViewerState;
    /**
     * When each root key change that lists the device key was signed.
     */
    rootKeyChangesNaming(account: Uint8Array | number[], device_key_id: Uint8Array | number[], ended: boolean): Float64Array;
    /**
     * The verified root key changes that lead to the pinned root key.
     */
    rootKeyChanges(account: Uint8Array | number[]): Uint8Array[];
    /**
     * When the change that replaced the root key was signed, if one did.
     */
    rootKeyReplacedAt(account: Uint8Array | number[], root_key: Uint8Array | number[]): number | undefined;
    /**
     * Signs in with `opener` on a device that knows nothing of the account.
     */
    signIn(opener: Opener, share: Uint8Array | number[], openers: Uint8Array | number[], statement: Uint8Array | number[], changes: Uint8Array[], system_time: number): OpenedAccount;
    /**
     * The root key that a root key statement names.
     */
    statedRootKey(account: Uint8Array | number[], envelope: Uint8Array | number[], system_time: number): Uint8Array;
    /**
     * Pins the root key of `recovery`, after the person was told.
     */
    takeRecovery(recovery: Recovery, system_time: number): number;
    /**
     * Verifies a published comment.
     */
    verifyComment(record: Uint8Array | number[], comment: Uint8Array | number[], standings: Uint8Array[], requested_post: Uint8Array | number[], system_time: number): VerifiedComment;
    /**
     * Verifies the derivation of a video or a recording of a post.
     */
    verifyDerivation(record: Uint8Array | number[], post: Uint8Array | number[], manifest: Uint8Array | number[], standings: Uint8Array[], requested_post: Uint8Array | number[], original: Uint8Array | number[], derivation: Uint8Array | number[], system_time: number): DerivedObject[];
    /**
     * Verifies the derivation of a video or a recording of a draft.
     */
    verifyDraftDerivation(draft: Uint8Array | number[], is_story: boolean, manifest: Uint8Array | number[], manifest_received_at: number, standings: Uint8Array[], requested: Uint8Array | number[], account: Uint8Array | number[], received_at: number, original: Uint8Array | number[], derivation: Uint8Array | number[], system_time: number): DerivedObject[];
    /**
     * Verifies the draft of a part of a collaboration.
     */
    verifyDraft(post: Uint8Array | number[], manifest: Uint8Array | number[] | null | undefined, manifest_received_at: number | null | undefined, standings: Uint8Array[], requested_post: Uint8Array | number[], account: Uint8Array | number[], received_at: number, system_time: number): VerifiedPost;
    /**
     * Verifies the likes and views of a part of a collaboration.
     */
    verifyFigures(record: Uint8Array | number[], draft: Uint8Array | number[], account: Uint8Array | number[], system_time: number): VerifiedFigures;
    /**
     * Verifies the derivations of the images of a post.
     */
    verifyImageVersions(record: Uint8Array | number[], post: Uint8Array | number[], manifest: Uint8Array | number[], standings: Uint8Array[], requested_post: Uint8Array | number[], derivations: Uint8Array[], system_time: number): ImageVersion[];
    /**
     * Verifies that a device of `account` asks for an opener.
     */
    verifyOpenerRequest(account: Uint8Array | number[], standing: Uint8Array | number[], request: Uint8Array | number[], system_time: number): OpenerEntry;
    /**
     * Verifies the list of the openers of `account`.
     */
    verifyOpeners(account: Uint8Array | number[], envelope: Uint8Array | number[], newest: Uint8Array | number[] | null | undefined, system_time: number): OpenerList;
    /**
     * Verifies a comment of the viewer's own account.
     */
    verifyOwnComment(comment: Uint8Array | number[], standings: Uint8Array[], account: Uint8Array | number[], received_at: number, system_time: number): VerifiedComment;
    /**
     * Verifies a published post.
     */
    verifyPost(record: Uint8Array | number[], post: Uint8Array | number[], manifest: Uint8Array | number[] | null | undefined, standings: Uint8Array[], requested_post: Uint8Array | number[] | null | undefined, requested_account: Uint8Array | number[] | null | undefined, system_time: number): VerifiedPost;
    /**
     * Verifies a provider entry and returns the provider's base URLs.
     */
    verifyProviderEntry(provider: Uint8Array | number[], envelope: Uint8Array | number[], system_time: number): string[];
    /**
     * Verifies what the root key says of the account's address.
     */
    verifyRecoveryConsent(account: Uint8Array | number[], envelope: Uint8Array | number[], newest: Uint8Array | number[] | null | undefined, system_time: number): RecoveryConsent;
    /**
     * Verifies the derivation of a video or a recording of a draft that the
     * members of an organisation share.
     */
    verifySharedDerivation(manifest: Uint8Array | number[], manifest_received_at: number, standings: Uint8Array[], account: Uint8Array | number[], original: Uint8Array | number[], is_sound: boolean, derivation: Uint8Array | number[], system_time: number): DerivedObject[];
    /**
     * When the hub recorded the device key, if the key standing answer says
     * that it acts for the account.
     */
    verifyStanding(account: Uint8Array | number[], device_key_id: Uint8Array | number[], envelope: Uint8Array | number[], system_time: number): number | undefined;
    /**
     * Verifies the derivation of the video of a story, for a moderator's
     * case also after the story's end.
     */
    verifyStoryDerivation(record: Uint8Array | number[], story: Uint8Array | number[], manifest: Uint8Array | number[], standings: Uint8Array[], requested_story: Uint8Array | number[], requested_account: Uint8Array | number[], derivation: Uint8Array | number[], system_time: number, for_case: boolean): DerivedObject[];
    /**
     * Verifies the draft of a part that is a story.
     */
    verifyStoryDraft(story: Uint8Array | number[], manifest: Uint8Array | number[] | null | undefined, manifest_received_at: number | null | undefined, standings: Uint8Array[], requested_story: Uint8Array | number[], account: Uint8Array | number[], mention: Uint8Array | number[] | null | undefined, received_at: number, system_time: number): VerifiedStory;
    /**
     * Verifies the story a moderation case names, also after its end.
     */
    verifyStoryForCase(record: Uint8Array | number[], story: Uint8Array | number[], manifest: Uint8Array | number[] | null | undefined, standings: Uint8Array[], requested_story: Uint8Array | number[], requested_account: Uint8Array | number[], mention: Uint8Array | number[] | null | undefined, system_time: number): VerifiedStory;
    /**
     * Verifies one story of an account's list.
     */
    verifyStory(record: Uint8Array | number[], story: Uint8Array | number[], manifest: Uint8Array | number[] | null | undefined, standings: Uint8Array[], requested_account: Uint8Array | number[], mention: Uint8Array | number[] | null | undefined, system_time: number): VerifiedStory;
    /**
     * Verifies a side's signature under the terms of a collaboration.
     */
    verifyTerms(signature: Uint8Array | number[], standings: Uint8Array[], account: Uint8Array | number[], terms: Uint8Array | number[], side: number, received_at: number, system_time: number): VerifiedTermsSignature;
}

/**
 * The first fault of a draft, or `undefined` if it can be signed.
 */
export function checkPostDraft(draft: PostDraft): DraftFault | undefined;

/**
 * Writes the clean copy of the sound in `files`.
 */
export function cleanSound(files: CopyHost): CleanFile;

/**
 * Writes the clean copy of the video in `files`.
 */
export function cleanVideo(files: CopyHost, max_duration_secs: number): CleanVideo;

/**
 * The content id of `data`, 33 bytes.
 */
export function contentId(data: Uint8Array | number[]): Uint8Array;

/**
 * The content id of `data`, 66 lowercase hex digits.
 */
export function contentIdText(data: Uint8Array | number[]): string;

/**
 * Writes the clean copy of a converted video.
 */
export function convertedVideo(files: CopyHost, video: EncodedVideo, max_duration_secs: number): CleanVideo;

/**
 * The modules of the QR code for an approval code.
 */
export function drawCode(text: string): Uint8Array;

/**
 * Every error code, so the TypeScript side can check its list.
 */
export function errorCodes(): string[];

/**
 * The audience of the hub whose root key is `hub_root_key`.
 */
export function hubAudience(hub_root_key: Uint8Array | number[]): Uint8Array;

/**
 * The largest original, in bytes, the hub accepts: the draft check's limit.
 */
export function hubImageMaxBytes(): number;

/**
 * The media type codes the hub accepts for originals.
 */
export function hubImageTypes(): Uint16Array;

/**
 * The media type code of a MIME type, if the protocol names it.
 */
export function mediaTypeCode(mime: string): number | undefined;

/**
 * The MIME type of a media type code, if this version knows it.
 */
export function mediaTypeMime(code: number): string | undefined;

/**
 * The post id of a post envelope, 66 lowercase hex digits.
 */
export function postIdText(envelope: Uint8Array | number[]): string;

/**
 * Reads the text of an approval code.
 */
export function readApprovalCode(text: string): ScannedCode;

/**
 * The text of a QR code in a picture.
 */
export function readCode(luma: Uint8Array | number[], width: number, height: number): string | undefined;

/**
 * Reads one version of the terms of a collaboration.
 */
export function readTerms(terms: Uint8Array | number[]): CollaborationTerms;

/**
 * The SHA-256 of `data`, 64 lowercase hex digits.
 */
export function sha256Text(data: Uint8Array | number[]): string;

/**
 * The code of what is wrong with the words of a story, or `undefined`.
 */
export function storyWordsFault(place: number, text: string): string | undefined;

/**
 * Reads what a decoder needs of the video in `files`.
 */
export function videoSource(files: CopyHost, max_duration_secs: number): VideoSource;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_approveddevice_free: (a: number, b: number) => void;
    readonly __wbg_backupkeys_free: (a: number, b: number) => void;
    readonly __wbg_cleanfile_free: (a: number, b: number) => void;
    readonly __wbg_cleanvideo_free: (a: number, b: number) => void;
    readonly __wbg_collaborationterms_free: (a: number, b: number) => void;
    readonly __wbg_derivedobject_free: (a: number, b: number) => void;
    readonly __wbg_draftfault_free: (a: number, b: number) => void;
    readonly __wbg_exportrequest_free: (a: number, b: number) => void;
    readonly __wbg_heldbackupkey_free: (a: number, b: number) => void;
    readonly __wbg_imageversion_free: (a: number, b: number) => void;
    readonly __wbg_messengerkeys_free: (a: number, b: number) => void;
    readonly __wbg_newdevice_free: (a: number, b: number) => void;
    readonly __wbg_newrecoveryconsent_free: (a: number, b: number) => void;
    readonly __wbg_objectcheck_free: (a: number, b: number) => void;
    readonly __wbg_offereddevice_free: (a: number, b: number) => void;
    readonly __wbg_openedaccount_free: (a: number, b: number) => void;
    readonly __wbg_opener_free: (a: number, b: number) => void;
    readonly __wbg_openerentry_free: (a: number, b: number) => void;
    readonly __wbg_openerinfo_free: (a: number, b: number) => void;
    readonly __wbg_openerlist_free: (a: number, b: number) => void;
    readonly __wbg_organisationkey_free: (a: number, b: number) => void;
    readonly __wbg_phrasefault_free: (a: number, b: number) => void;
    readonly __wbg_postblock_free: (a: number, b: number) => void;
    readonly __wbg_postdraft_free: (a: number, b: number) => void;
    readonly __wbg_recovery_free: (a: number, b: number) => void;
    readonly __wbg_recoveryconsent_free: (a: number, b: number) => void;
    readonly __wbg_rootkey_free: (a: number, b: number) => void;
    readonly __wbg_scannedcode_free: (a: number, b: number) => void;
    readonly __wbg_sealedtoopener_free: (a: number, b: number) => void;
    readonly __wbg_session_free: (a: number, b: number) => void;
    readonly __wbg_shownapproval_free: (a: number, b: number) => void;
    readonly __wbg_signedcomment_free: (a: number, b: number) => void;
    readonly __wbg_signedmanifest_free: (a: number, b: number) => void;
    readonly __wbg_signedopenerlist_free: (a: number, b: number) => void;
    readonly __wbg_signedpost_free: (a: number, b: number) => void;
    readonly __wbg_signedstatement_free: (a: number, b: number) => void;
    readonly __wbg_signedstory_free: (a: number, b: number) => void;
    readonly __wbg_staffkey_free: (a: number, b: number) => void;
    readonly __wbg_storydraft_free: (a: number, b: number) => void;
    readonly __wbg_termspart_free: (a: number, b: number) => void;
    readonly __wbg_unconfirmeddevice_free: (a: number, b: number) => void;
    readonly __wbg_verifiedcomment_free: (a: number, b: number) => void;
    readonly __wbg_verifiedfigures_free: (a: number, b: number) => void;
    readonly __wbg_verifiedpost_free: (a: number, b: number) => void;
    readonly __wbg_verifiedstory_free: (a: number, b: number) => void;
    readonly __wbg_verifiedtermssignature_free: (a: number, b: number) => void;
    readonly __wbg_videosource_free: (a: number, b: number) => void;
    readonly __wbg_viewerstate_free: (a: number, b: number) => void;
    readonly approveddevice_account: (a: number) => [number, number];
    readonly approveddevice_certificate: (a: number) => [number, number];
    readonly approveddevice_rootKey: (a: number) => [number, number];
    readonly approveddevice_session: (a: number) => number;
    readonly backupkeys_open: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly backupkeys_reseal: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number, number];
    readonly backupkeys_sealFor: (a: number, b: number) => [number, number, number, number];
    readonly checkPostDraft: (a: number) => number;
    readonly cleanSound: (a: any) => [number, number, number];
    readonly cleanVideo: (a: any, b: number) => [number, number, number];
    readonly cleanfile_contentIdText: (a: number) => [number, number];
    readonly cleanfile_durationMillis: (a: number) => number;
    readonly cleanfile_size: (a: number) => number;
    readonly cleanvideo_file: (a: number) => number;
    readonly cleanvideo_hasSound: (a: number) => number;
    readonly cleanvideo_height: (a: number) => number;
    readonly cleanvideo_hiddenStart: (a: number) => number;
    readonly cleanvideo_width: (a: number) => number;
    readonly collaborationterms_agreed: (a: number) => [number, number];
    readonly collaborationterms_answerDays: (a: number) => number;
    readonly collaborationterms_changeRounds: (a: number) => number;
    readonly collaborationterms_commissionRate: (a: number) => number;
    readonly collaborationterms_firstText: (a: number) => [number, number];
    readonly collaborationterms_lastStart: (a: number) => number;
    readonly collaborationterms_monthlyFee: (a: number) => number;
    readonly collaborationterms_number: (a: number) => number;
    readonly collaborationterms_owner: (a: number) => number;
    readonly collaborationterms_parts: (a: number) => [number, number];
    readonly collaborationterms_payer: (a: number) => number;
    readonly collaborationterms_publicDays: (a: number) => number;
    readonly collaborationterms_requestText: (a: number) => [number, number];
    readonly collaborationterms_secondText: (a: number) => [number, number];
    readonly collaborationterms_sharesFigures: (a: number) => number;
    readonly collaborationterms_termsIdText: (a: number) => [number, number];
    readonly collaborationterms_title: (a: number) => [number, number];
    readonly contentId: (a: number, b: number) => [number, number];
    readonly contentIdText: (a: number, b: number) => [number, number];
    readonly convertedVideo: (a: any, b: any, c: number) => [number, number, number];
    readonly derivedobject_contentId: (a: number) => [number, number];
    readonly derivedobject_locations: (a: number) => [number, number];
    readonly derivedobject_playlist: (a: number) => number;
    readonly derivedobject_size: (a: number) => number;
    readonly draftfault_block: (a: number) => number;
    readonly draftfault_code: (a: number) => [number, number];
    readonly drawCode: (a: number, b: number) => [number, number, number, number];
    readonly errorCodes: () => [number, number];
    readonly exportrequest_body: (a: number) => [number, number];
    readonly exportrequest_generate: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly exportrequest_open: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly heldbackupkey_key: (a: number) => [number, number];
    readonly heldbackupkey_number: (a: number) => number;
    readonly hubAudience: (a: number, b: number) => [number, number, number, number];
    readonly hubImageMaxBytes: () => number;
    readonly hubImageTypes: () => [number, number];
    readonly imageversion_contentId: (a: number) => [number, number];
    readonly imageversion_height: (a: number) => number;
    readonly imageversion_locations: (a: number) => [number, number];
    readonly imageversion_mediaType: (a: number) => number;
    readonly imageversion_original: (a: number) => [number, number];
    readonly imageversion_size: (a: number) => number;
    readonly imageversion_width: (a: number) => number;
    readonly mediaTypeCode: (a: number, b: number) => number;
    readonly mediaTypeMime: (a: number) => [number, number];
    readonly messengerkeys_view: (a: number) => any;
    readonly newdevice_boxName: (a: number) => [number, number];
    readonly newdevice_code: (a: number) => [number, number];
    readonly newdevice_digits: (a: number, b: number, c: number) => [number, number, number, number];
    readonly newdevice_offer: (a: number) => [number, number];
    readonly newdevice_openAnswer: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly newdevice_scan: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly newdevice_show: (a: number, b: number) => [number, number, number];
    readonly newrecoveryconsent_envelope: (a: number) => [number, number];
    readonly newrecoveryconsent_salt: (a: number) => any;
    readonly objectcheck_finish: (a: number) => [number, number];
    readonly objectcheck_new: (a: number, b: number, c: number) => [number, number, number];
    readonly objectcheck_received: (a: number) => number;
    readonly objectcheck_update: (a: number, b: number, c: number) => [number, number];
    readonly offereddevice_approve: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly offereddevice_fromCode: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly openedaccount_account: (a: number) => [number, number];
    readonly openedaccount_openers: (a: number) => number;
    readonly openedaccount_rootKey: (a: number) => number;
    readonly opener_entry: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number];
    readonly opener_fromSecret: (a: number, b: number) => [number, number, number];
    readonly opener_id: (a: number) => [number, number];
    readonly opener_openShare: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly openerentry_info: (a: number) => number;
    readonly openerinfo_credentialId: (a: number) => [number, number];
    readonly openerinfo_id: (a: number) => [number, number];
    readonly openerinfo_madeOn: (a: number) => number;
    readonly openerinfo_name: (a: number) => [number, number];
    readonly openerlist_envelope: (a: number) => [number, number];
    readonly openerlist_none: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly openerlist_openers: (a: number) => [number, number];
    readonly organisationkey_generateRoot: (a: number, b: number) => [number, number, number];
    readonly organisationkey_generateVoice: (a: number, b: number) => [number, number, number];
    readonly organisationkey_keyId: (a: number) => [number, number];
    readonly organisationkey_rootKey: (a: number) => [number, number, number];
    readonly organisationkey_session: (a: number, b: number) => [number, number, number];
    readonly organisationkey_shareWith: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number, number];
    readonly organisationkey_shareWithSelf: (a: number, b: number) => [number, number, number, number];
    readonly organisationkey_verifyingKey: (a: number) => [number, number];
    readonly phrasefault_kind: (a: number) => [number, number];
    readonly phrasefault_position: (a: number) => number;
    readonly postIdText: (a: number, b: number) => [number, number, number, number];
    readonly postblock_altText: (a: number) => [number, number];
    readonly postblock_aspectRatio: (a: number) => number;
    readonly postblock_durationMs: (a: number) => number;
    readonly postblock_height: (a: number) => number;
    readonly postblock_imageLocations: (a: number) => [number, number];
    readonly postblock_imageMediaType: (a: number) => number;
    readonly postblock_imageOriginal: (a: number) => [number, number];
    readonly postblock_imageSize: (a: number) => [number, number];
    readonly postblock_kind: (a: number) => [number, number];
    readonly postblock_recordingOriginal: (a: number) => [number, number];
    readonly postblock_recordingSize: (a: number) => [number, number];
    readonly postblock_text: (a: number) => [number, number];
    readonly postblock_title: (a: number) => [number, number];
    readonly postblock_typeCode: (a: number) => number;
    readonly postblock_width: (a: number) => number;
    readonly postdraft_addImage: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number];
    readonly postdraft_addSound: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number];
    readonly postdraft_addText: (a: number, b: number, c: number) => void;
    readonly postdraft_addVideo: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number];
    readonly postdraft_new: (a: number, b: number, c: number) => number;
    readonly readApprovalCode: (a: number, b: number) => [number, number, number];
    readonly readCode: (a: number, b: number, c: number, d: number) => [number, number];
    readonly readTerms: (a: number, b: number) => [number, number, number];
    readonly recovery_recoveredAt: (a: number) => [number, number, number];
    readonly recovery_rootKey: (a: number) => [number, number];
    readonly recoveryconsent_envelope: (a: number) => [number, number];
    readonly recoveryconsent_hasAddress: (a: number) => number;
    readonly recoveryconsent_isFor: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly recoveryconsent_none: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly recoveryconsent_wayBack: (a: number) => number;
    readonly rootkey_backupKey: (a: number) => [number, number, number, number];
    readonly rootkey_backupKeys: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly rootkey_certifyDevice: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly rootkey_change: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number) => [number, number, number, number];
    readonly rootkey_deleteAccount: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly rootkey_exportForDeviceStorage: (a: number) => any;
    readonly rootkey_fromPhrase: (a: number, b: number) => [number, number, number];
    readonly rootkey_generate: () => [number, number, number];
    readonly rootkey_keyId: (a: number) => [number, number];
    readonly rootkey_openBackup: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number, number];
    readonly rootkey_phrase: (a: number) => any;
    readonly rootkey_recover: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number, number];
    readonly rootkey_replaceLost: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number, number];
    readonly rootkey_resealBackup: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number, number];
    readonly rootkey_reservationBody: (a: number) => [number, number];
    readonly rootkey_restore: (a: number, b: number) => [number, number, number];
    readonly rootkey_revokeDevice: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly rootkey_signBackupKey: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly rootkey_signOpeners: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly rootkey_signOpenersWith: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly rootkey_signRecoveryConsent: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly rootkey_verifyingKey: (a: number) => [number, number];
    readonly scannedcode_boxName: (a: number) => [number, number];
    readonly scannedcode_shownByNewDevice: (a: number) => number;
    readonly sealedtoopener_id: (a: number) => [number, number];
    readonly sealedtoopener_share: (a: number) => [number, number];
    readonly session_account: (a: number) => [number, number];
    readonly session_accountText: (a: number) => [number, number];
    readonly session_addDeviceBody: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly session_audience: (a: number) => [number, number];
    readonly session_createAccountBody: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly session_deviceKey: (a: number) => [number, number];
    readonly session_deviceKeyId: (a: number) => [number, number];
    readonly session_exportForDeviceStorage: (a: number) => [number, number, number];
    readonly session_generate: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly session_isSignedOut: (a: number) => number;
    readonly session_messengerKeys: (a: number, b: number, c: bigint) => [number, number, number];
    readonly session_openShare: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly session_receivingKey: (a: number, b: number) => [number, number, number, number];
    readonly session_requestOpener: (a: number, b: number, c: number) => [number, number, number, number];
    readonly session_restore: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly session_sealBackup: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly session_signComment: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly session_signImageStory: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly session_signManifest: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly session_signOut: (a: number, b: number) => [number, number, number];
    readonly session_signPost: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly session_signRequest: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number, number];
    readonly session_signStory: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly session_signStoryManifest: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number) => [number, number, number];
    readonly session_signTerms: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly session_signVideoStory: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly session_signVideoStoryManifest: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly sha256Text: (a: number, b: number) => [number, number];
    readonly shownapproval_boxName: (a: number) => [number, number];
    readonly shownapproval_code: (a: number) => [number, number];
    readonly shownapproval_show: (a: number, b: number, c: number) => [number, number, number];
    readonly shownapproval_takeOffer: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly signedcomment_body: (a: number) => [number, number];
    readonly signedcomment_commentId: (a: number) => [number, number];
    readonly signedcomment_commentIdText: (a: number) => [number, number];
    readonly signedcomment_envelope: (a: number) => [number, number];
    readonly signedmanifest_body: (a: number) => [number, number];
    readonly signedmanifest_envelope: (a: number) => [number, number];
    readonly signedmanifest_manifestId: (a: number) => [number, number];
    readonly signedmanifest_manifestIdText: (a: number) => [number, number];
    readonly signedopenerlist_envelope: (a: number) => [number, number];
    readonly signedopenerlist_shares: (a: number) => [number, number];
    readonly signedpost_body: (a: number) => [number, number];
    readonly signedpost_envelope: (a: number) => [number, number];
    readonly signedpost_postId: (a: number) => [number, number];
    readonly signedpost_postIdText: (a: number) => [number, number];
    readonly signedstatement_body: (a: number) => [number, number];
    readonly signedstatement_envelope: (a: number) => [number, number];
    readonly signedstory_body: (a: number) => [number, number];
    readonly signedstory_envelope: (a: number) => [number, number];
    readonly signedstory_storyId: (a: number) => [number, number];
    readonly signedstory_storyIdText: (a: number) => [number, number];
    readonly staffkey_exportForDeviceStorage: (a: number) => any;
    readonly staffkey_generate: () => [number, number, number];
    readonly staffkey_keyId: (a: number) => [number, number];
    readonly staffkey_restore: (a: number, b: number) => [number, number, number];
    readonly staffkey_signRequest: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number, number];
    readonly staffkey_verifyingKeyText: (a: number) => [number, number];
    readonly storyWordsFault: (a: number, b: number, c: number) => [number, number];
    readonly storydraft_new: (a: number, b: number, c: number) => number;
    readonly storydraft_setForApproval: (a: number) => void;
    readonly storydraft_setMention: (a: number, b: number, c: number) => void;
    readonly storydraft_setWords: (a: number, b: number, c: number, d: number) => void;
    readonly termspart_by: (a: number) => number;
    readonly termspart_kind: (a: number) => number;
    readonly termspart_lastDay: (a: number) => number;
    readonly termspart_price: (a: number) => number;
    readonly termspart_shows: (a: number) => [number, number];
    readonly unconfirmeddevice_confirm: (a: number, b: number, c: number) => [number, number, number];
    readonly unconfirmeddevice_nonce: (a: number) => [number, number];
    readonly verifiedcomment_accountText: (a: number) => [number, number];
    readonly verifiedcomment_commentIdText: (a: number) => [number, number];
    readonly verifiedcomment_createdAt: (a: number) => number;
    readonly verifiedcomment_language: (a: number) => [number, number];
    readonly verifiedcomment_postIdText: (a: number) => [number, number];
    readonly verifiedcomment_receivedAt: (a: number) => [number, number];
    readonly verifiedcomment_signerKeyId: (a: number) => [number, number];
    readonly verifiedcomment_text: (a: number) => [number, number];
    readonly verifiedfigures_likes: (a: number) => number;
    readonly verifiedfigures_takenAt: (a: number) => number;
    readonly verifiedfigures_views: (a: number) => number;
    readonly verifiedpost_account: (a: number) => [number, number];
    readonly verifiedpost_accountText: (a: number) => [number, number];
    readonly verifiedpost_blocks: (a: number) => [number, number];
    readonly verifiedpost_createdAt: (a: number) => number;
    readonly verifiedpost_language: (a: number) => [number, number];
    readonly verifiedpost_manifestIdText: (a: number) => [number, number];
    readonly verifiedpost_paidPartnership: (a: number) => number;
    readonly verifiedpost_postId: (a: number) => [number, number];
    readonly verifiedpost_postIdText: (a: number) => [number, number];
    readonly verifiedpost_publishedAt: (a: number) => number;
    readonly verifiedpost_receivedAt: (a: number) => number;
    readonly verifiedpost_signerKeyId: (a: number) => [number, number];
    readonly verifiedstory_accountText: (a: number) => [number, number];
    readonly verifiedstory_altText: (a: number) => [number, number];
    readonly verifiedstory_aspectRatio: (a: number) => number;
    readonly verifiedstory_createdAt: (a: number) => number;
    readonly verifiedstory_expiresAt: (a: number) => number;
    readonly verifiedstory_hasMention: (a: number) => number;
    readonly verifiedstory_imageLocations: (a: number) => [number, number];
    readonly verifiedstory_imageMediaType: (a: number) => number;
    readonly verifiedstory_imageOriginal: (a: number) => [number, number];
    readonly verifiedstory_imageSize: (a: number) => [number, number];
    readonly verifiedstory_kind: (a: number) => [number, number];
    readonly verifiedstory_language: (a: number) => [number, number];
    readonly verifiedstory_manifestIdText: (a: number) => [number, number];
    readonly verifiedstory_mentionedText: (a: number) => [number, number];
    readonly verifiedstory_paidPartnership: (a: number) => number;
    readonly verifiedstory_publishedAt: (a: number) => number;
    readonly verifiedstory_receivedAt: (a: number) => number;
    readonly verifiedstory_storyIdText: (a: number) => [number, number];
    readonly verifiedstory_text: (a: number) => [number, number];
    readonly verifiedstory_video: (a: number) => number;
    readonly verifiedstory_wordsPlace: (a: number) => number;
    readonly verifiedstory_wordsText: (a: number) => [number, number];
    readonly verifiedtermssignature_forItself: (a: number) => number;
    readonly verifiedtermssignature_signedAt: (a: number) => number;
    readonly videoSource: (a: any, b: number) => [number, number, number];
    readonly videosource_codec: (a: number) => [number, number];
    readonly videosource_colour: (a: number) => [number, number];
    readonly videosource_deep: (a: number) => number;
    readonly videosource_description: (a: number) => [number, number];
    readonly videosource_height: (a: number) => number;
    readonly videosource_keys: (a: number) => [number, number];
    readonly videosource_micros: (a: number) => number;
    readonly videosource_onItsSide: (a: number) => number;
    readonly videosource_places: (a: number) => [number, number];
    readonly videosource_sizes: (a: number) => [number, number];
    readonly videosource_times: (a: number) => [number, number];
    readonly videosource_width: (a: number) => number;
    readonly viewerstate_addHubKeyCertificate: (a: number, b: number, c: number, d: number) => [number, number];
    readonly viewerstate_backupKey: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_clockFloor: (a: number) => [number, number, number];
    readonly viewerstate_exportForDeviceStorage: (a: number) => [number, number];
    readonly viewerstate_keyStandings: (a: number, b: number, c: number, d: number, e: number, f: bigint) => [number, number, number, number];
    readonly viewerstate_knowsRevocation: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly viewerstate_lostKeyReplacedAt: (a: number, b: number, c: number) => [number, number, number, number];
    readonly viewerstate_new: (a: number, b: number) => [number, number, number];
    readonly viewerstate_pinOwnRootKey: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly viewerstate_pinReplacedRootKey: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number];
    readonly viewerstate_pinRootKey: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_pinnedRootKey: (a: number, b: number, c: number) => [number, number, number, number];
    readonly viewerstate_recoveredAt: (a: number, b: number, c: number) => [number, number, number, number];
    readonly viewerstate_recovery: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_restore: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly viewerstate_rootKeyChanges: (a: number, b: number, c: number) => [number, number, number, number];
    readonly viewerstate_rootKeyChangesNaming: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly viewerstate_rootKeyReplacedAt: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly viewerstate_signIn: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => [number, number, number];
    readonly viewerstate_statedRootKey: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly viewerstate_takeRecovery: (a: number, b: number, c: number) => [number, number, number];
    readonly viewerstate_verifyComment: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number];
    readonly viewerstate_verifyDerivation: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number) => [number, number, number, number];
    readonly viewerstate_verifyDraft: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number) => [number, number, number];
    readonly viewerstate_verifyDraftDerivation: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number, q: number, r: number, s: number) => [number, number, number, number];
    readonly viewerstate_verifyFigures: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_verifyImageVersions: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number, number];
    readonly viewerstate_verifyOpenerRequest: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_verifyOpeners: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_verifyOwnComment: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number];
    readonly viewerstate_verifyPost: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly viewerstate_verifyProviderEntry: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly viewerstate_verifyRecoveryConsent: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly viewerstate_verifySharedDerivation: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number, number];
    readonly viewerstate_verifyStanding: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number, number];
    readonly viewerstate_verifyStory: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly viewerstate_verifyStoryDerivation: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number, q: number) => [number, number, number, number];
    readonly viewerstate_verifyStoryDraft: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number, q: number) => [number, number, number];
    readonly viewerstate_verifyStoryForCase: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number) => [number, number, number];
    readonly viewerstate_verifyTerms: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number];
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __externref_drop_slice: (a: number, b: number) => void;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
