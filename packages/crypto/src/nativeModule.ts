// The module of the phone builds: the UniFFI bindings of crates/ws-native in
// the shape of the WebAssembly module, so that core.ts wraps either one.
//
// Two things differ from WebAssembly on purpose. A root key and a session go
// out and come in sealed under a key that only native code holds, so their
// stored form is no JavaScript value here. And what the phone app does not
// use is missing: staff keys, and the clean copy of a video, which
// phoneCopy.ts makes.

import { type Given, type Messenger, type Module, unixSeconds } from "./core.ts";
import { errorCodes } from "./errors.ts";
// Also checks that the bindings fit the library, and throws if they do not.
import * as native from "./generated/native/index";
import type * as wasm from "./generated/ws_ffi.js";
import { messenger } from "./nativeMessenger.ts";
import { handRootStorageKey } from "./rootStorageKey.ts";

/** Runs a native call. An error of the client core becomes an `Error` whose message is its code. */
function run<T>(use: () => T): T {
  try {
    return use();
  } catch (error) {
    // One class per crate, with the code as its text.
    for (const kind of [native.ClientError, native.Failure]) {
      if (kind.hasInner(error)) throw new Error(String(error.inner));
    }
    throw error;
  }
}

/** `crypto.getRandomValues` for Hermes, from the client core's random source. */
export function getRandomValues<T extends ArrayBufferView>(into: T): T {
  const bytes = new Uint8Array(into.buffer, into.byteOffset, into.byteLength);
  for (let at = 0; at < bytes.length; at += 32) {
    bytes.set(run(native.randomBytes).subarray(0, bytes.length - at), at);
  }
  return into;
}

/** What the caller frees: a native handle, or nothing for a plain record. */
function owned<T extends object>(value: T, handle?: { uniffiDestroy(): void }) {
  const free = () => handle?.uniffiDestroy();
  // The WebAssembly classes have both. Nothing here disposes by the symbol,
  // which Hermes may lack.
  return { ...value, free, [Symbol.dispose]: free };
}

function missing(): never {
  throw new Error("the phone build does not have this");
}

/** The native key of each root key that this module made, for a call that takes two. */
const nativeKeys = new WeakMap<object, native.RootKey>();

/** The native handles of openers, for the calls that take one. */
const nativeOpeners = new WeakMap<object, native.Opener>();
const nativeEntries = new WeakMap<object, native.OpenerEntry>();
const nativeLists = new WeakMap<object, native.OpenerList>();
const nativeConsents = new WeakMap<object, native.RecoveryConsent>();
const nativeRecoveries = new WeakMap<object, native.Recovery>();

function handleOf<T>(handles: WeakMap<object, T>, made: object): T {
  const handle = handles.get(made);
  if (handle === undefined) throw new TypeError("a handle of another module");
  return handle;
}

function opener(key: native.Opener): wasm.Opener {
  const made: wasm.Opener = owned(
    {
      id: () => key.id(),
      entry: (...given: Given<Parameters<wasm.Opener["entry"]>>) => {
        const [account, hub, root, credential, name, at] = given;
        const id = credential ?? undefined;
        return openerEntry(run(() => key.entry(account, hub, root, id, name, BigInt(at))));
      },
      openShare: (account: Uint8Array, root: Uint8Array, share: Uint8Array) =>
        rootKey(run(() => key.openShare(account, root, share))),
    },
    key,
  );
  nativeOpeners.set(made, key);
  return made;
}

function openerEntry(entry: native.OpenerEntry): wasm.OpenerEntry {
  const made: wasm.OpenerEntry = owned({ info: () => openerInfo(entry.info()) }, entry);
  nativeEntries.set(made, entry);
  return made;
}

const openerInfo = (made: native.OpenerInfo): wasm.OpenerInfo =>
  owned({ ...made, credentialId: made.credentialId });

function openerList(list: native.OpenerList): wasm.OpenerList {
  const made: wasm.OpenerList = owned(
    { openers: () => list.openers().map(openerInfo), envelope: () => list.envelope() },
    list,
  );
  nativeLists.set(made, list);
  return made;
}

function recoveryConsent(consent: native.RecoveryConsent): wasm.RecoveryConsent {
  const made: wasm.RecoveryConsent = owned(
    {
      hasAddress: () => consent.hasAddress(),
      wayBack: () => consent.wayBack(),
      isFor: (address: string, salt: Uint8Array) => consent.isFor(address, salt),
      envelope: () => consent.envelope(),
    },
    consent,
  );
  nativeConsents.set(made, consent);
  return made;
}

function foundRecovery(recovery: native.Recovery): wasm.Recovery {
  const made: wasm.Recovery = owned(
    {
      rootKey: () => recovery.rootKey(),
      recoveredAt: () => Number(recovery.recoveredAt()),
    },
    recovery,
  );
  nativeRecoveries.set(made, recovery);
  return made;
}

const signedOpeners = ({ envelope, shares }: native.SignedOpenerList): wasm.SignedOpenerList =>
  owned({ envelope, shares: shares.map((share) => owned(share)) });

function newDevice(device: native.NewDevice): wasm.NewDevice {
  return owned(
    {
      code: () => device.code(),
      boxName: () => device.boxName(),
      offer: () => device.offer(),
      digits: (nonce: Uint8Array) => run(() => device.digits(nonce)),
      openAnswer: (answer: Uint8Array, at: number) => {
        const approved = run(() => device.openAnswer(answer, BigInt(at)));
        return owned(
          {
            account: () => approved.account(),
            rootKey: () => approved.rootKey(),
            certificate: () => approved.certificate(),
            session: () => session(approved.session()),
          },
          approved,
        );
      },
    },
    device,
  );
}

const offeredDevice = (device: native.OfferedDevice): wasm.OfferedDevice =>
  owned(
    {
      approve: (key: wasm.RootKey, account: Uint8Array, at: number) =>
        run(() => device.approve(handleOf(nativeKeys, key), account, BigInt(at))),
    },
    device,
  );

const unconfirmedDevice = (device: native.UnconfirmedDevice): wasm.UnconfirmedDevice =>
  owned(
    {
      nonce: () => device.nonce(),
      confirm: (digits: string) => offeredDevice(run(() => device.confirm(digits))),
    },
    device,
  );

const shownApproval = (approval: native.ShownApproval): wasm.ShownApproval =>
  owned(
    {
      code: () => approval.code(),
      boxName: () => approval.boxName(),
      takeOffer: (offer: Uint8Array, at: number) =>
        unconfirmedDevice(run(() => approval.takeOffer(offer, BigInt(at)))),
    },
    approval,
  );

const backupKeys = (keys: native.BackupKeys): wasm.BackupKeys =>
  owned(
    {
      sealFor: (next: wasm.RootKey) => run(() => keys.sealFor(handleOf(nativeKeys, next))),
      open: (sealed: Uint8Array, device: Uint8Array, at: number) =>
        run(() => keys.open(sealed, device, BigInt(at))),
      reseal: (sealed: Uint8Array, device: Uint8Array, at: number, backupKey: Uint8Array) =>
        run(() => keys.reseal(sealed, device, BigInt(at), backupKey)),
    },
    keys,
  );

function rootKey(key: native.RootKey): wasm.RootKey {
  const made: wasm.RootKey = owned(
    {
      verifyingKey: () => key.verifyingKey(),
      keyId: () => key.keyId(),
      reservationBody: () => key.reservationBody(),
      phrase: () => native.writePhrase(key),
      exportForDeviceStorage: () => {
        handRootStorageKey();
        return run(() => native.sealRootKey(key));
      },
      certifyDevice: (account: Uint8Array, device: Uint8Array, at: number) =>
        run(() => key.certifyDevice(account, device, BigInt(at))),
      revokeDevice: (account: Uint8Array, id: Uint8Array, at: number) =>
        owned(run(() => key.revokeDevice(account, id, BigInt(at)))),
      deleteAccount: (account: Uint8Array, hub: Uint8Array, at: number) =>
        owned(run(() => key.deleteAccount(account, hub, BigInt(at)))),
      backupKey: () => run(() => key.backupKey()),
      signBackupKey: (account: Uint8Array, number: number, at: number) =>
        owned(run(() => key.signBackupKey(account, number, BigInt(at)))),
      openBackup: (sealed: Uint8Array, device: Uint8Array, account: Uint8Array, at: number) =>
        run(() => key.openBackup(sealed, device, account, BigInt(at))),
      resealBackup: (
        sealed: Uint8Array,
        device: Uint8Array,
        account: Uint8Array,
        at: number,
        backupKey: Uint8Array,
      ) => run(() => key.resealBackup(sealed, device, account, BigInt(at), backupKey)),
      backupKeys: (account: Uint8Array, earlier: Uint8Array | null | undefined) =>
        backupKeys(run(() => key.backupKeys(account, earlier ?? undefined))),
      signOpeners: (before: wasm.OpenerList, keep: Uint8Array[], at: number) =>
        signedOpeners(run(() => key.signOpeners(handleOf(nativeLists, before), keep, BigInt(at)))),
      signOpenersWith: (...given: Given<Parameters<wasm.RootKey["signOpenersWith"]>>) => {
        const [before, keep, entry, at] = given;
        const [list, added] = [handleOf(nativeLists, before), handleOf(nativeEntries, entry)];
        return signedOpeners(run(() => key.signOpenersWith(list, keep, added, BigInt(at))));
      },
      change: (...given: Given<Parameters<wasm.RootKey["change"]>>) => {
        const [account, hub, next, previous, keep, end, at] = given;
        const newKey = handleOf(nativeKeys, next);
        const before = previous ?? undefined;
        return run(() => key.change(account, hub, newKey, before, keep, end, BigInt(at)));
      },
      replaceLost: (...given: Given<Parameters<wasm.RootKey["replaceLost"]>>) => {
        const [account, hub, old, previous, keep, end, at] = given;
        const before = previous ?? undefined;
        return run(() => key.replaceLost(account, hub, old, before, keep, end, BigInt(at)));
      },
      signRecoveryConsent: (...given: Given<Parameters<wasm.RootKey["signRecoveryConsent"]>>) => {
        const [before, address, wayBack, at] = given;
        const consent = handleOf(nativeConsents, before);
        const text = address ?? undefined;
        const signed = run(() => key.signRecoveryConsent(consent, text, wayBack, BigInt(at)));
        return owned({ envelope: signed.envelope, salt: signed.salt });
      },
      recover: (...given: Given<Parameters<wasm.RootKey["recover"]>>) => {
        const [account, hub, old, previous, end, consent, at] = given;
        const before = previous ?? undefined;
        return run(() => key.recover(account, hub, old, before, end, consent, BigInt(at)));
      },
    },
    key,
  );
  nativeKeys.set(made, key);
  return made;
}

class Owned {
  free(): void {}

  [Symbol.dispose](): void {
    this.free();
  }
}

class PhraseFault extends Owned implements wasm.PhraseFault {
  readonly kind: string;
  readonly position: number | undefined;

  constructor(fault: native.PhraseFault) {
    super();
    const kinds = {
      [native.PhraseFault_Tags.WrongWord]: "wrong_word",
      [native.PhraseFault_Tags.WrongCount]: "wrong_count",
      [native.PhraseFault_Tags.WrongChecksum]: "wrong_checksum",
    };
    this.kind = kinds[fault.tag];
    this.position =
      fault.tag === native.PhraseFault_Tags.WrongWord ? fault.inner.position : undefined;
  }
}

function fromPhrase(phrase: string): wasm.RootKey {
  const { key, fault } = native.readPhrase(phrase);
  if (fault !== undefined) throw new PhraseFault(fault);
  if (key === undefined) throw new Error("unexpected");
  return rootKey(key);
}

class PostDraft extends Owned implements wasm.PostDraft {
  readonly draft: native.PostDraft;

  constructor(language: string | null | undefined, paidPartnership: boolean) {
    super();
    this.draft = { blocks: [], paidPartnership, ...(language != null && { language }) };
  }

  addText(text: string): void {
    this.draft.blocks.push(native.DraftBlock.Text.new({ text }));
  }

  addImage(...image: Parameters<typeof draftImage>): void {
    this.draft.blocks.push(native.DraftBlock.Image.new({ image: draftImage(...image) }));
  }

  addVideo(
    contentId: Uint8Array,
    size: number,
    width: number,
    height: number,
    durationMillis: number,
    altText: string,
    poster: Uint8Array,
    posterSize: number,
  ): void {
    const sizes = { size: BigInt(size), posterSize: BigInt(posterSize) };
    const video = { contentId, width, height, durationMillis, altText, poster, ...sizes };
    this.draft.blocks.push(native.DraftBlock.Video.new({ video }));
  }

  addSound(
    contentId: Uint8Array,
    size: number,
    durationMillis: number,
    title: string,
    coverId: Uint8Array | undefined,
    coverSize: number,
    altText: string,
  ): void {
    const cover = coverId && { contentId: coverId, size: BigInt(coverSize), altText };
    const file = { contentId, size: BigInt(size), durationMillis, title };
    const sound = { ...file, ...(cover && { cover }) };
    this.draft.blocks.push(native.DraftBlock.Sound.new({ sound }));
  }
}

class StoryDraft extends Owned implements wasm.StoryDraft {
  readonly draft: native.StoryDraft;

  constructor(language: string | null | undefined, paidPartnership: boolean) {
    super();
    this.draft = { paidPartnership, forApproval: false, ...(language != null && { language }) };
  }

  setWords(place: number, text: string): void {
    this.draft.words = { place, text };
  }

  setMention(account: Uint8Array): void {
    this.draft.mention = account;
  }

  setForApproval(): void {
    this.draft.forApproval = true;
  }
}

/** The native draft of one that this module made. */
function storyDraftOf(made: wasm.StoryDraft): native.StoryDraft {
  if (!(made instanceof StoryDraft)) throw new TypeError("a draft of another module");
  return made.draft;
}

function draftImage(
  contentId: Uint8Array,
  size: number,
  mediaType: number,
  width: number,
  height: number,
  aspectRatio: number,
  altText: string,
): native.DraftImage {
  return { contentId, size: BigInt(size), mediaType, width, height, aspectRatio, altText };
}

/** The native draft of one that this module made. */
function draftOf(made: wasm.PostDraft): native.PostDraft {
  if (!(made instanceof PostDraft)) throw new TypeError("a draft of another module");
  return made.draft;
}

/** The one video of a draft that holds nothing else, as a video story takes it. */
function videoOf(made: wasm.PostDraft): native.DraftVideo {
  const [only, ...others] = draftOf(made).blocks;
  if (only?.tag !== native.DraftBlock_Tags.Video || others.length > 0) {
    throw new Error("invalid_input");
  }
  return only.inner.video;
}

function comment(made: native.VerifiedComment): wasm.VerifiedComment {
  const { createdAt, receivedAt, ...rest } = made;
  return owned({
    ...rest,
    createdAt: Number(createdAt),
    receivedAt: receivedAt === undefined ? undefined : Number(receivedAt),
    language: made.language,
  });
}

/** The native session of each one that this module made, for the calls that take one. */
const nativeSessions = new WeakMap<object, native.Session>();

function sessionOf(made: wasm.Session): native.Session {
  const key = nativeSessions.get(made);
  if (key === undefined) throw new TypeError("a session of another module");
  return key;
}

/** Opens the conversations of a session, for `loadMessenger`. */
export function openMessenger(
  session: wasm.Session,
  names: string[],
  values: Uint8Array[],
  now: bigint,
): Messenger {
  const key = sessionOf(session);
  return messenger(
    run(() => native.Messenger.open(key, names, values, now)),
    run,
  );
}

function session(key: native.Session): wasm.Session {
  const made: wasm.Session = owned(
    {
      account: () => key.account(),
      accountText: () => key.accountText(),
      audience: () => key.audience(),
      deviceKey: () => key.deviceKey(),
      deviceKeyId: () => key.deviceKeyId(),
      isSignedOut: () => key.isSignedOut(),
      exportForDeviceStorage: () => run(() => native.sealSession(key)),
      signRequest: (method: string, path: string, query: string, body: Uint8Array, at: number) =>
        run(() => key.signRequest(method, path, query, body, BigInt(at))),
      createAccountBody: (certificate: Uint8Array, root: Uint8Array, at: number) =>
        run(() => key.createAccountBody(certificate, root, BigInt(at))),
      addDeviceBody: (certificate: Uint8Array, root: Uint8Array, at: number) =>
        run(() => key.addDeviceBody(certificate, root, BigInt(at))),
      signManifest: (draft: wasm.PostDraft, provider: Uint8Array, at: number) =>
        owned(run(() => key.signManifest(draftOf(draft), provider, BigInt(at)))),
      signPost: (draft: wasm.PostDraft, manifest: Uint8Array | null | undefined, at: number) =>
        owned(run(() => native.signPost(key, draftOf(draft), manifest ?? undefined, BigInt(at)))),
      signComment: (
        post: Uint8Array,
        text: string,
        language: string | null | undefined,
        at: number,
      ) => owned(run(() => key.signComment(post, text, language ?? undefined, BigInt(at)))),
      signTerms: (terms: Uint8Array, side: number, at: number) =>
        run(() => key.signTerms(terms, side, BigInt(at))),
      signStory: (text: string, draft: wasm.StoryDraft, at: number) =>
        owned(run(() => key.signStory(text, storyDraftOf(draft), BigInt(at)))),
      signStoryManifest: (...given: Given<Parameters<wasm.Session["signStoryManifest"]>>) => {
        const [id, size, type, width, height, ratio, alt, provider, at] = given;
        const image = draftImage(id, size, type, width, height, ratio, alt);
        return owned(run(() => key.signStoryManifest(image, provider, BigInt(at))));
      },
      signImageStory: (...given: Given<Parameters<wasm.Session["signImageStory"]>>) => {
        const [id, size, type, width, height, ratio, alt, manifest, made, at] = given;
        const image = draftImage(id, size, type, width, height, ratio, alt);
        const draft = storyDraftOf(made);
        return owned(run(() => key.signImageStory(image, manifest, draft, BigInt(at))));
      },
      signVideoStoryManifest: (made: wasm.PostDraft, provider: Uint8Array, at: number) =>
        owned(run(() => key.signVideoStoryManifest(videoOf(made), provider, BigInt(at)))),
      signVideoStory: (...given: Given<Parameters<wasm.Session["signVideoStory"]>>) => {
        const [made, manifest, draft, at] = given;
        const sign = () =>
          key.signVideoStory(videoOf(made), manifest, storyDraftOf(draft), BigInt(at));
        return owned(run(sign));
      },
      receivingKey: (at: number) => run(() => key.receivingKey(BigInt(at))),
      openShare: (organisation: Uint8Array, expected: Uint8Array, share: Uint8Array) =>
        organisationKey(run(() => key.openShare(organisation, expected, share))),
      requestOpener: (entry: wasm.OpenerEntry, at: number) =>
        run(() => key.requestOpener(handleOf(nativeEntries, entry), BigInt(at))),
      sealBackup: (index: Uint8Array, backupKey: Uint8Array) =>
        run(() => key.sealBackup(index, backupKey)),
      signOut: (at: number) => owned(run(() => key.signOut(BigInt(at)))),
      messengerKeys: missing,
    },
    key,
  );
  nativeSessions.set(made, key);
  return made;
}

function organisationKey(key: native.OrganisationKey): wasm.OrganisationKey {
  return owned(
    {
      verifyingKey: () => key.verifyingKey(),
      keyId: () => key.keyId(),
      rootKey: () => rootKey(run(() => key.rootKey())),
      session: (device: wasm.Session) => session(run(() => key.session(sessionOf(device)))),
      shareWithSelf: (device: wasm.Session) => run(() => key.shareWithSelf(sessionOf(device))),
      shareWith: (...given: Given<Parameters<wasm.OrganisationKey["shareWith"]>>) => {
        const [viewer, account, standing, receiving, at] = given;
        if (!(viewer instanceof ViewerState)) throw new TypeError("a state of another module");
        return viewer.use((state) =>
          key.shareWith(state, account, standing, receiving, BigInt(at)),
        );
      },
    },
    key,
  );
}

function post(made: native.VerifiedPost): wasm.VerifiedPost {
  return owned({
    ...made,
    createdAt: Number(made.createdAt),
    receivedAt: Number(made.receivedAt),
    publishedAt: Number(made.publishedAt),
    language: made.language,
    manifestIdText: made.manifestIdText,
    blocks: made.blocks.map(block),
  });
}

function block(made: native.PostBlock): wasm.PostBlock {
  const kinds = {
    [native.BlockKind.Text]: "text",
    [native.BlockKind.Image]: "image",
    [native.BlockKind.Video]: "video",
    [native.BlockKind.Audio]: "audio",
    [native.BlockKind.Unsupported]: "unsupported",
  };
  return owned({
    typeCode: made.typeCode,
    kind: kinds[made.kind],
    text: made.text,
    imageOriginal: made.imageOriginal,
    aspectRatio: made.aspectRatio,
    altText: made.altText,
    imageSize: made.imageSize === undefined ? undefined : Number(made.imageSize),
    imageMediaType: made.imageMediaType,
    imageLocations: made.imageLocations,
    recordingOriginal: made.recordingOriginal,
    recordingSize: made.recordingSize === undefined ? undefined : Number(made.recordingSize),
    durationMs: made.durationMs,
    width: made.width,
    height: made.height,
    title: made.title,
  });
}

function story(made: native.VerifiedStory): wasm.VerifiedStory {
  const { content } = made;
  const video = content.tag === native.VerifiedStoryContent_Tags.Video ? content.inner[0] : null;
  const image = content.tag === native.VerifiedStoryContent_Tags.Image ? content.inner[0] : null;
  return owned({
    storyIdText: made.storyIdText,
    accountText: made.accountText,
    createdAt: Number(made.createdAt),
    receivedAt: Number(made.receivedAt),
    publishedAt: Number(made.publishedAt),
    expiresAt: Number(made.expiresAt),
    language: made.language,
    paidPartnership: made.paidPartnership,
    kind: video !== null ? "video" : image === null ? "text" : "image",
    text: content.tag === native.VerifiedStoryContent_Tags.Text ? content.inner.text : "",
    manifestIdText: image?.manifestIdText,
    imageOriginal: image?.imageOriginal,
    aspectRatio: image?.aspectRatio,
    altText: image?.altText,
    imageSize: image === null ? undefined : Number(image.imageSize),
    imageMediaType: image?.imageMediaType,
    imageLocations: image?.imageLocations ?? [],
    video: video === null ? undefined : block(video),
    wordsPlace: made.words?.place,
    wordsText: made.words?.text,
    mentionedText: made.mentionedText,
    hasMention: made.hasMention,
  });
}

class ViewerState extends Owned implements wasm.ViewerState {
  readonly #state: native.ViewerState;

  constructor(hub: Uint8Array, restored?: native.ViewerState) {
    super();
    this.#state = restored ?? run(() => new native.ViewerState(hub));
  }

  static restore(hub: Uint8Array, stored: Uint8Array, at: number): ViewerState {
    const state = run(() => native.ViewerState.restore(hub, stored, BigInt(at)));
    // As the WebAssembly adapter: a floor past the last time does not load.
    unixSeconds(Number(state.clockFloor()));
    return new ViewerState(hub, state);
  }

  use<T>(call: (state: native.ViewerState) => T): T {
    return run(() => call(this.#state));
  }

  exportForDeviceStorage(): Uint8Array {
    return this.#state.exportForDeviceStorage();
  }

  clockFloor(): number {
    return Number(this.#state.clockFloor());
  }

  keyStandings(account: Uint8Array, standings: Uint8Array[], at: bigint): string {
    return run(() => this.#state.keyStandings(account, standings, at));
  }

  addHubKeyCertificate(envelope: Uint8Array, at: number): void {
    run(() => this.#state.addHubKeyCertificate(envelope, BigInt(at)));
  }

  pinRootKey(account: Uint8Array, envelope: Uint8Array, changes: Uint8Array[], at: number): number {
    return Number(run(() => this.#state.pinRootKey(account, envelope, changes, BigInt(at))));
  }

  pinReplacedRootKey(
    account: Uint8Array,
    envelope: Uint8Array,
    changes: Uint8Array[],
    agreed: Uint8Array,
    at: number,
  ): number {
    const now = BigInt(at);
    return Number(
      run(() => this.#state.pinReplacedRootKey(account, envelope, changes, agreed, now)),
    );
  }

  statedRootKey(account: Uint8Array, envelope: Uint8Array, at: number): Uint8Array {
    return run(() => this.#state.statedRootKey(account, envelope, BigInt(at)));
  }

  lostKeyReplacedAt(account: Uint8Array): number | undefined {
    const at = run(() => this.#state.lostKeyReplacedAt(account));
    return at === undefined ? undefined : Number(at);
  }

  recovery(
    account: Uint8Array,
    envelope: Uint8Array,
    changes: Uint8Array[],
    at: number,
  ): wasm.Recovery | undefined {
    const found = run(() => this.#state.recovery(account, envelope, changes, BigInt(at)));
    return found === undefined ? undefined : foundRecovery(found);
  }

  takeRecovery(recovery: wasm.Recovery, at: number): number {
    const found = handleOf(nativeRecoveries, recovery);
    return Number(run(() => this.#state.takeRecovery(found, BigInt(at))));
  }

  recoveredAt(account: Uint8Array): number | undefined {
    const at = run(() => this.#state.recoveredAt(account));
    return at === undefined ? undefined : Number(at);
  }

  verifyRecoveryConsent(
    account: Uint8Array,
    envelope: Uint8Array,
    newest: Uint8Array | null | undefined,
    at: number,
  ): wasm.RecoveryConsent {
    const held = newest ?? undefined;
    return recoveryConsent(
      run(() => this.#state.verifyRecoveryConsent(account, envelope, held, BigInt(at))),
    );
  }

  pinOwnRootKey(account: Uint8Array, key: Uint8Array): void {
    run(() => this.#state.pinOwnRootKey(account, key));
  }

  backupKey(
    account: Uint8Array,
    statement: Uint8Array,
    held: Uint8Array | null | undefined,
    at: number,
  ): wasm.HeldBackupKey {
    return owned(
      run(() => this.#state.backupKey(account, statement, held ?? undefined, BigInt(at))),
    );
  }

  signIn(...given: Given<Parameters<wasm.ViewerState["signIn"]>>): wasm.OpenedAccount {
    const [by, share, openers, statement, changes, at] = given;
    const key = handleOf(nativeOpeners, by);
    const opened = run(() =>
      this.#state.signIn(key, share, openers, statement, changes, BigInt(at)),
    );
    return owned(
      {
        account: () => opened.account(),
        rootKey: () => rootKey(opened.rootKey()),
        openers: () => openerList(opened.openers()),
      },
      opened,
    );
  }

  verifyOpeners(
    account: Uint8Array,
    envelope: Uint8Array,
    newest: Uint8Array | null | undefined,
    at: number,
  ): wasm.OpenerList {
    const held = newest ?? undefined;
    return openerList(run(() => this.#state.verifyOpeners(account, envelope, held, BigInt(at))));
  }

  verifyOpenerRequest(
    account: Uint8Array,
    standing: Uint8Array,
    request: Uint8Array,
    at: number,
  ): wasm.OpenerEntry {
    return openerEntry(
      run(() => this.#state.verifyOpenerRequest(account, standing, request, BigInt(at))),
    );
  }

  pinnedRootKey(account: Uint8Array): Uint8Array | undefined {
    return run(() => this.#state.pinnedRootKey(account));
  }

  rootKeyChanges(account: Uint8Array): Uint8Array[] {
    return run(() => this.#state.rootKeyChanges(account));
  }

  rootKeyReplacedAt(account: Uint8Array, key: Uint8Array): number | undefined {
    const at = run(() => this.#state.rootKeyReplacedAt(account, key));
    return at === undefined ? undefined : Number(at);
  }

  rootKeyChangesNaming(account: Uint8Array, id: Uint8Array, ended: boolean): Float64Array {
    const at = run(() => this.#state.rootKeyChangesNaming(account, id, ended));
    return Float64Array.from(at, Number);
  }

  verifyStanding(
    account: Uint8Array,
    id: Uint8Array,
    envelope: Uint8Array,
    at: number,
  ): number | undefined {
    const recorded = run(() => this.#state.verifyStanding(account, id, envelope, BigInt(at)));
    return recorded === undefined ? undefined : Number(recorded);
  }

  knowsRevocation(account: Uint8Array, id: Uint8Array): boolean {
    return run(() => this.#state.knowsRevocation(account, id));
  }

  verifyProviderEntry(provider: Uint8Array, envelope: Uint8Array, at: number): string[] {
    return run(() => this.#state.verifyProviderEntry(provider, envelope, BigInt(at)));
  }

  verifyPost(...given: Given<Parameters<wasm.ViewerState["verifyPost"]>>): wasm.VerifiedPost {
    const [record, envelope, manifest, standings, id, account, at] = given;
    const [media, asked, author] = [manifest ?? undefined, id ?? undefined, account ?? undefined];
    const verify = () =>
      this.#state.verifyPost(record, envelope, media, standings, asked, author, BigInt(at));
    return post(run(verify));
  }

  verifyDraft(...given: Given<Parameters<wasm.ViewerState["verifyDraft"]>>): wasm.VerifiedPost {
    const [envelope, manifest, manifestAt, standings, id, account, received, at] = given;
    const media = manifest ?? undefined;
    const mediaAt = manifestAt == null ? undefined : BigInt(manifestAt);
    const [receivedAt, now] = [BigInt(received), BigInt(at)];
    const verify = () =>
      this.#state.verifyDraft(envelope, media, mediaAt, standings, id, account, receivedAt, now);
    return post(run(verify));
  }

  verifyStoryDraft(
    ...given: Given<Parameters<wasm.ViewerState["verifyStoryDraft"]>>
  ): wasm.VerifiedStory {
    const [envelope, manifest, manifestAt, standings, id, account, mention, received, at] = given;
    const media = manifest ?? undefined;
    const mediaAt = manifestAt == null ? undefined : BigInt(manifestAt);
    const [name, receivedAt, now] = [mention ?? undefined, BigInt(received), BigInt(at)];
    const verify = () =>
      this.#state.verifyStoryDraft(
        envelope,
        media,
        mediaAt,
        standings,
        id,
        account,
        name,
        receivedAt,
        now,
      );
    return story(run(verify));
  }

  verifyDraftDerivation(
    ...given: Given<Parameters<wasm.ViewerState["verifyDraftDerivation"]>>
  ): wasm.DerivedObject[] {
    const [draft, isStory, media, mediaAt, standings, id, account, received, ...rest] = given;
    const [original, derivation, at] = rest;
    const [manifestAt, receivedAt, now] = [BigInt(mediaAt), BigInt(received), BigInt(at)];
    const verify = () =>
      this.#state.verifyDraftDerivation(
        draft,
        isStory,
        media,
        manifestAt,
        standings,
        id,
        account,
        receivedAt,
        original,
        derivation,
        now,
      );
    return run(verify).map((made) => owned({ ...made, size: Number(made.size) }));
  }

  verifySharedDerivation(
    ...given: Given<Parameters<wasm.ViewerState["verifySharedDerivation"]>>
  ): wasm.DerivedObject[] {
    const [media, mediaAt, standings, account, original, isSound, derivation, at] = given;
    const [manifestAt, now] = [BigInt(mediaAt), BigInt(at)];
    const verify = () =>
      this.#state.verifySharedDerivation(
        media,
        manifestAt,
        standings,
        account,
        original,
        isSound,
        derivation,
        now,
      );
    return run(verify).map((made) => owned({ ...made, size: Number(made.size) }));
  }

  verifyDerivation(
    ...given: Given<Parameters<wasm.ViewerState["verifyDerivation"]>>
  ): wasm.DerivedObject[] {
    const [record, envelope, media, standings, id, original, derivation, at] = given;
    const time = BigInt(at);
    const verify = () =>
      this.#state.verifyDerivation(
        record,
        envelope,
        media,
        standings,
        id,
        original,
        derivation,
        time,
      );
    return run(verify).map((made) => owned({ ...made, size: Number(made.size) }));
  }

  verifyImageVersions(
    ...given: Given<Parameters<wasm.ViewerState["verifyImageVersions"]>>
  ): wasm.ImageVersion[] {
    const [record, envelope, media, standings, id, derivations, at] = given;
    const time = BigInt(at);
    const verify = () =>
      this.#state.verifyImageVersions(record, envelope, media, standings, id, derivations, time);
    return run(verify).map((made) => owned({ ...made, size: Number(made.size) }));
  }

  verifyComment(
    ...given: Given<Parameters<wasm.ViewerState["verifyComment"]>>
  ): wasm.VerifiedComment {
    const [record, envelope, standings, id, at] = given;
    return comment(
      run(() => this.#state.verifyComment(record, envelope, standings, id, BigInt(at))),
    );
  }

  verifyOwnComment(
    ...given: Given<Parameters<wasm.ViewerState["verifyOwnComment"]>>
  ): wasm.VerifiedComment {
    const [envelope, standings, account, received, at] = given;
    const verify = () =>
      this.#state.verifyOwnComment(envelope, standings, account, BigInt(received), BigInt(at));
    return comment(run(verify));
  }

  verifyTerms(
    ...given: Given<Parameters<wasm.ViewerState["verifyTerms"]>>
  ): wasm.VerifiedTermsSignature {
    const [signature, standings, account, terms, side, received, at] = given;
    const [receivedAt, now] = [BigInt(received), BigInt(at)];
    const verify = () =>
      this.#state.verifyTerms(signature, standings, account, terms, side, receivedAt, now);
    const { signedAt, forItself } = run(verify);
    return owned({ signedAt: Number(signedAt), forItself });
  }

  verifyFigures(
    ...given: Given<Parameters<wasm.ViewerState["verifyFigures"]>>
  ): wasm.VerifiedFigures {
    const [record, draft, account, at] = given;
    const figures = run(() => this.#state.verifyFigures(record, draft, account, BigInt(at)));
    return owned({
      likes: Number(figures.likes),
      views: Number(figures.views),
      takenAt: Number(figures.takenAt),
    });
  }

  verifyStory(...given: Given<Parameters<wasm.ViewerState["verifyStory"]>>): wasm.VerifiedStory {
    const [record, envelope, manifest, standings, account, mention, at] = given;
    const media = manifest ?? undefined;
    const name = mention ?? undefined;
    const verify = () =>
      this.#state.verifyStory(record, envelope, media, standings, account, name, BigInt(at));
    return story(run(verify));
  }

  verifyStoryForCase(): never {
    return missing();
  }

  verifyStoryDerivation(
    ...given: Given<Parameters<wasm.ViewerState["verifyStoryDerivation"]>>
  ): wasm.DerivedObject[] {
    const [record, envelope, manifest, standings, id, account, derivation, at, forCase] = given;
    const time = BigInt(at);
    const verify = () =>
      this.#state.verifyStoryDerivation(
        record,
        envelope,
        manifest,
        standings,
        id,
        account,
        derivation,
        time,
        forCase,
      );
    return run(verify).map((made) => owned({ ...made, size: Number(made.size) }));
  }

  override free(): void {
    this.#state.uniffiDestroy();
  }
}

class ObjectCheck extends Owned implements wasm.ObjectCheck {
  readonly #check: native.ObjectCheck;

  constructor(id: Uint8Array, size: number) {
    super();
    this.#check = run(() => new native.ObjectCheck(id, BigInt(size)));
  }

  get received(): number {
    return Number(this.#check.received());
  }

  update(data: Uint8Array): void {
    run(() => this.#check.update(data));
  }

  finish(): void {
    run(() => this.#check.finish());
  }

  override free(): void {
    this.#check.uniffiDestroy();
  }
}

export const nativeModule: Module = {
  RootKey: {
    generate: () => rootKey(run(() => native.RootKey.generate())),
    restore: (sealed) => {
      handRootStorageKey();
      return rootKey(run(() => native.openRootKey(sealed)));
    },
    fromPhrase,
  },
  PhraseFault,
  Session: {
    generate: (account, hub) => session(run(() => native.Session.generate(account, hub))),
    restore: (hub, sealed) => session(run(() => native.openSession(sealed, hub))),
  },
  OrganisationKey: {
    generateRoot: (id) => organisationKey(run(() => native.OrganisationKey.generateRoot(id))),
    generateVoice: (id) => organisationKey(run(() => native.OrganisationKey.generateVoice(id))),
  },
  Opener: { fromSecret: (secret) => opener(run(() => native.Opener.fromSecret(secret))) },
  OpenerList: {
    none: (account, hub) => openerList(run(() => native.OpenerList.none(account, hub))),
  },
  RecoveryConsent: {
    none: (account, hub) => recoveryConsent(run(() => native.RecoveryConsent.none(account, hub))),
  },
  NewDevice: {
    show: (hub) => newDevice(run(() => native.NewDevice.show(hub))),
    scan: (code, hub) => newDevice(run(() => native.NewDevice.scan(code, hub))),
  },
  OfferedDevice: {
    fromCode: (code, offer, hub) =>
      offeredDevice(run(() => native.OfferedDevice.fromCode(code, offer, hub))),
  },
  ShownApproval: {
    show: (hub, at) => shownApproval(run(() => native.ShownApproval.show(hub, BigInt(at)))),
  },
  StaffKey: { generate: missing, restore: missing },
  ExportRequest: {
    generate: (account, hub) => {
      const request = run(() => native.ExportRequest.generate(account, hub));
      const open = (signature: string, sealed: Uint8Array, at: number) =>
        run(() => native.openExport(request, signature, sealed, BigInt(at)));
      return owned({ body: () => request.body(), open }, request);
    },
  },
  ViewerState,
  ObjectCheck,
  PostDraft,
  StoryDraft,
  contentId: native.contentId,
  contentIdText: native.contentIdText,
  sha256Text: native.sha256Text,
  postIdText: (envelope) => run(() => native.postIdText(envelope)),
  readTerms: (bytes) => {
    const { parts, payer, commissionRate, monthlyFee, lastStart, ...terms } = run(() =>
      native.readTerms(bytes),
    );
    return owned({
      ...terms,
      payer,
      commissionRate,
      monthlyFee,
      lastStart,
      parts: parts.map(({ price, ...part }) => owned({ ...part, price })),
    });
  },
  hubAudience: (hub) => run(() => native.hubAudience(hub)),
  readApprovalCode: (text) => owned(run(() => native.readApprovalCode(text))),
  drawCode: (text) => run(() => native.drawCode(text)),
  readCode: (luma, width, height) => native.readCode(luma, width, height),
  mediaTypeCode: native.mediaTypeCode,
  mediaTypeMime: native.mediaTypeMime,
  hubImageTypes: () => Uint16Array.from(native.hubImageTypes()),
  hubImageMaxBytes: () => Number(native.hubImageMaxBytes()),
  errorCodes: native.errorCodes,
  checkPostDraft: (made) => {
    const fault = native.checkPostDraft(draftOf(made));
    if (fault === undefined) return undefined;
    // The enum counts the codes in the order that `errorCodes` lists them.
    return owned({ code: errorCodes[fault.code] ?? "unexpected", block: fault.block });
  },
  storyWordsFault: (place, text) => {
    const fault = native.storyWordsFault({ place, text });
    return fault === undefined ? undefined : (errorCodes[fault] ?? "unexpected");
  },
};
