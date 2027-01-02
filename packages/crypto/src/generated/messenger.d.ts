/* tslint:disable */
/* eslint-disable */

/**
 * The conversations of the device of one [`Session`], over
 * `ws_mls::Messenger`, whose documentation says when to call what.
 *
 * Ids are lowercase hex, and MLS messages, key packages and standings
 * base64url, as the hub writes them. An operation answers in JSON:
 *
 * - `{"ask": account}`: ask the directory for the account, hand what
 *   [`ViewerState::key_standings`](crate::ViewerState::key_standings) makes of
 *   the answer to [`learn`](Self::learn) and repeat the operation.
 * - `null`: the messenger refused, and nothing changed. `{"refused": why}` is
 *   the same for a group that would hold too many devices, `group_full`, or
 *   get too many at once, `too_many_added`, and for an account that nobody can
 *   take out before it is back with a device, `no_device`.
 * - `{"outcome": what}`: it worked. Write each row of [`changes`](Self::changes) with the
 *   [`change`](Self::change) of it, all or none, and call
 *   [`saved`](Self::saved), which gives the result. `outcome` is what the
 *   app stores in the same write. If the write fails, drop the messenger and
 *   open it from what the store holds.
 */
export class Messenger {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The other accounts in a conversation, as `ws_mls::Messenger::accounts`
     * says it.
     */
    accounts(conversation: string): string[];
    /**
     * The account whose device added this one, as
     * `ws_mls::Messenger::added_by` says it.
     */
    addedBy(conversation: string): string | undefined;
    /**
     * Takes the hub's answer to the [`request`](Self::request): the code of
     * its refusal, or `None`.
     */
    answered(conversation: string, refusal: string | null | undefined, now: bigint): string;
    /**
     * Encrypts the reference to a photo that is at a provider, as
     * [`encrypt`](Self::encrypt) does a text. The caption may be empty.
     */
    attach(conversation: string, message: string, photo: string, caption: string, now: bigint): string;
    /**
     * The account whose commit this device refused, as
     * `ws_mls::Messenger::blamed` says it.
     */
    blamed(conversation: string): string | undefined;
    /**
     * The new bytes of a row of [`changes`](Self::changes), or `None` to
     * delete it.
     */
    change(name: string): Uint8Array | undefined;
    /**
     * The names of the rows to write, 64 hex digits each.
     */
    changes(): string[];
    /**
     * Whether a group can have this name.
     *
     * # Errors
     *
     * The code of the first rule that it breaks.
     */
    checkName(name: string): void;
    /**
     * Whether a text can be sent.
     *
     * # Errors
     *
     * The code of the first rule that it breaks.
     */
    check(text: string): void;
    /**
     * Starts a direct chat with the one of `accounts`, or a `group` with
     * them. Outcome: its id.
     */
    create(accounts: string[], group: boolean, packages: string[], now: bigint): string;
    /**
     * The ids of the device keys in a conversation.
     */
    devices(conversation: string): string[];
    /**
     * Seals a photo for one conversation: the key, 32 bytes, and then what to
     * upload. The photo was prepared as one of a post is.
     *
     * # Errors
     *
     * [`MediaTypeNotSupported`](ErrorCode::MediaTypeNotSupported) for another
     * type than those of a post and for an AVIF that [`reveal`](Self::reveal)
     * refuses, and [`OverLimit`](ErrorCode::OverLimit) by the limit of a post,
     * so that every receiver loads and shows it.
     */
    enclose(media_type: string, photo: Uint8Array | number[]): Uint8Array;
    /**
     * Encrypts the name of a group under the id `message`, as
     * [`encrypt`](Self::encrypt) does a text.
     */
    encryptName(conversation: string, message: string, name: string, now: bigint): string;
    /**
     * Encrypts a text under the id `message` of 32 hex digits. `reply_to`
     * names what it answers: a message that `reply_account` sent, or without
     * an account a story by its content id. Result: the message for the hub.
     */
    encrypt(conversation: string, message: string, text: string, reply_to: string | null | undefined, reply_account: string | null | undefined, now: bigint): string;
    /**
     * Makes the request that takes `account` out of a group.
     */
    expel(conversation: string, account: string, now: bigint): string;
    /**
     * Before the first entry of a page of the queue: from now on only a new
     * answer of the directory says that it does not list a device. With
     * `all`, no earlier answer counts any more.
     */
    forget(all: boolean): void;
    /**
     * The conversations of the device whose session made `keys`, a
     * `MessengerKeys` of the other module. The copy of the keys that this gets
     * is wiped. They are the last argument, as in `Session::restore`.
     */
    constructor(account: Uint8Array | number[], names: string[], values: Uint8Array[], keys: Uint8Array | number[]);
    /**
     * A name for a row in the place of one that would tell the store something.
     */
    hide(name: string): string;
    /**
     * Makes the request that brings `accounts` into a group, with `packages` of
     * their devices.
     */
    invite(conversation: string, accounts: string[], packages: string[], now: bigint): string;
    /**
     * Takes what the directory says of `account`, as
     * [`ViewerState::key_standings`](crate::ViewerState::key_standings)
     * verified it: this does not check it again.
     */
    learn(account: string, standings: string): void;
    /**
     * Leaves a conversation with every device of the account. If another
     * commit comes first, [`refresh`](Self::refresh) makes the request again.
     */
    leave(conversation: string, now: bigint): string;
    /**
     * The device keys of `account` that the directory lists as active, or
     * `None` if it was not asked since [`forget`](Self::forget).
     */
    listed(account: string): string[] | undefined;
    /**
     * The accounts of a conversation without a device in it, as
     * `ws_mls::Messenger::missing` says it.
     */
    missing(conversation: string): string[];
    /**
     * The lines in the sealed bytes of `part`, one of the parts of
     * [`read_index`](Self::read_index), in the form of
     * [`seal_lines`](Self::seal_lines). A message that this version cannot
     * show has no text, and no id either if it cannot read it at all.
     *
     * # Errors
     *
     * [`HashMismatch`](ErrorCode::HashMismatch) for other bytes than the
     * index names, and the errors of messaging section 11.4.
     */
    openLines(part: string, sealed: Uint8Array | number[]): string;
    /**
     * The plaintext, in base64url, of a text message whose `evidence` came
     * from [`process`](Self::process) with `plaintext` `null`: what a report of
     * it shows the hub.
     *
     * # Errors
     *
     * The code of the first rule that the text breaks, which no such message does.
     */
    plaintext(message: string, text: string, reply_to?: string | null, reply_account?: string | null): string;
    /**
     * Makes a key package. Result: the package. It refuses for a device that
     * holds the keys of `ws_mls::MOST_PACKAGES`.
     */
    prepare(last_resort: boolean, now: bigint): string;
    /**
     * Processes an entry of the queue as the hub served it, with the tree of
     * a welcome. Outcome: an object whose `kind` is `message`, `joined`,
     * `name`, `changed`, `devices_go`, `ended`, `left_out`, `repeated`,
     * `refused` or `stuck`. The `evidence` of a message is what a report of it needs beside
     * the text, the group, the sender and the time, or `null` for one that
     * nobody can report: one that this version cannot show, or that came
     * without a tag.
     * An entry that this version cannot read is refused.
     */
    process(entry: string, tree: string | null | undefined, now: bigint): string;
    /**
     * What [`write_index`](Self::write_index) made the payload of, for one
     * that [`RootKey::open_backup`](crate::RootKey::open_backup) verified:
     * this does not check it again.
     *
     * # Errors
     *
     * The payload errors of messaging section 11.3.
     */
    readIndex(payload: Uint8Array | number[]): string;
    /**
     * Makes the request that removes the devices that have to go and adds
     * those of `packages`, if there are any, or the leave that waits.
     */
    refresh(conversation: string, packages: string[], now: bigint): string;
    /**
     * Starts a conversation in place of `old`, as [`create`](Self::create)
     * does, with everybody who belongs to it. `packages` can lack some of them.
     * `without` is the account that it leaves out, which only
     * [`blamed`](Self::blamed) names.
     */
    replace(old: string, without: string | null | undefined, accounts: string[], group: boolean, packages: string[], now: bigint): string;
    /**
     * Says that the hub took the last package of last resort, so the keys of
     * those before it go in 31 days.
     */
    replaced(now: bigint): string;
    /**
     * What a conversation takes the place of, as `ws_mls::Messenger::replaces`
     * says it: `{"group_id": id, "without": account or null}`, or `null`.
     */
    replaces(conversation: string): string;
    /**
     * The request that waits for the hub, `{"create": body}`,
     * `{"commit": body}` or `{"leave": body}` with the body of the route, or
     * `null`.
     */
    request(conversation: string): string;
    /**
     * The photo in `sealed`, as a provider served it for the reference `photo`
     * of a message. No hub has seen it, so this asks of an AVIF what the hub
     * asks of that of a post before any decoder reads it: one still picture in
     * the form that our apps write, and nothing else in the file.
     *
     * # Errors
     *
     * [`HashMismatch`](ErrorCode::HashMismatch) for other bytes than the
     * message names. [`Malformed`](ErrorCode::Malformed) and
     * [`SizeMismatch`](ErrorCode::SizeMismatch) if the sender named a wrong
     * key or size. `Malformed` also for an AVIF in another form.
     */
    reveal(photo: string, sealed: Uint8Array | number[]): Uint8Array;
    /**
     * Says that the changes are on disk, and gives the result of the operation
     * in JSON.
     */
    saved(): string;
    /**
     * Seals as many of `lines`, from the first on, as one part of a backup
     * holds: a JSON list of `MessageLine` with its `conversation` and its
     * `place` in it. Returns how many it took, 4 bytes with the high one
     * first, then the key of the part, 32 bytes, and then what to upload.
     *
     * # Errors
     *
     * [`InvalidInput`](ErrorCode::InvalidInput) for a line that no backup
     * holds (messaging section 11.1) and for an empty list, and
     * [`OverLimit`](ErrorCode::OverLimit) if the first line alone is too long.
     */
    sealLines(lines: string): Uint8Array;
    /**
     * Seals a row of the app's own for the store, bound to its name.
     */
    seal(name: string, text: string): Uint8Array;
    /**
     * Opens what [`seal`](Self::seal) made under this name.
     *
     * # Errors
     *
     * [`StateCorrupt`](ErrorCode::StateCorrupt).
     */
    unseal(name: string, sealed: Uint8Array | number[]): string;
    /**
     * The payload of the index of a backup, for
     * [`Session::seal_backup`](crate::Session::seal_backup): JSON with the
     * `account`, `written_at`, `conversations` and `parts`. A conversation is
     * its `id`, either the account it is `with` or a `group` with a `name` and
     * the `others`, and the group that it `replaces` if the device shows both
     * as one. A group can have a `founder` and a `thread`. A part is a
     * `content_id`, a `key` and a `size`.
     *
     * # Errors
     *
     * [`InvalidInput`](ErrorCode::InvalidInput),
     * [`Malformed`](ErrorCode::Malformed) for a conversation named twice and
     * a name that no group can have, and [`OverLimit`](ErrorCode::OverLimit)
     * for more than one index holds.
     */
    writeIndex(index: string): Uint8Array;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_messenger_free: (a: number, b: number) => void;
    readonly messenger_accounts: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_addedBy: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_answered: (a: number, b: number, c: number, d: number, e: number, f: bigint) => [number, number, number, number];
    readonly messenger_attach: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: bigint) => [number, number, number, number];
    readonly messenger_blamed: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_change: (a: number, b: number, c: number) => [number, number];
    readonly messenger_changes: (a: number) => [number, number];
    readonly messenger_check: (a: number, b: number, c: number) => [number, number];
    readonly messenger_checkName: (a: number, b: number, c: number) => [number, number];
    readonly messenger_create: (a: number, b: number, c: number, d: number, e: number, f: number, g: bigint) => [number, number, number, number];
    readonly messenger_devices: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_enclose: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly messenger_encrypt: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: bigint) => [number, number, number, number];
    readonly messenger_encryptName: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: bigint) => [number, number, number, number];
    readonly messenger_expel: (a: number, b: number, c: number, d: number, e: number, f: bigint) => [number, number, number, number];
    readonly messenger_forget: (a: number, b: number) => void;
    readonly messenger_from_keys: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly messenger_hide: (a: number, b: number, c: number) => [number, number];
    readonly messenger_invite: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: bigint) => [number, number, number, number];
    readonly messenger_learn: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly messenger_leave: (a: number, b: number, c: number, d: bigint) => [number, number, number, number];
    readonly messenger_listed: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_missing: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_openLines: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly messenger_plaintext: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number, number];
    readonly messenger_prepare: (a: number, b: number, c: bigint) => [number, number, number, number];
    readonly messenger_process: (a: number, b: number, c: number, d: number, e: number, f: bigint) => [number, number, number, number];
    readonly messenger_readIndex: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_refresh: (a: number, b: number, c: number, d: number, e: number, f: bigint) => [number, number, number, number];
    readonly messenger_replace: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: bigint) => [number, number, number, number];
    readonly messenger_replaced: (a: number, b: bigint) => [number, number, number, number];
    readonly messenger_replaces: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_request: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_reveal: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly messenger_saved: (a: number) => [number, number, number, number];
    readonly messenger_seal: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly messenger_sealLines: (a: number, b: number, c: number) => [number, number, number, number];
    readonly messenger_unseal: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly messenger_writeIndex: (a: number, b: number, c: number) => [number, number, number, number];
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __externref_drop_slice: (a: number, b: number) => void;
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
