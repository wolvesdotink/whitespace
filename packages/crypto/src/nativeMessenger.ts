// The conversations of a device on a phone, in the shape of the WebAssembly
// module. Both bindings come from the same methods, so only the errors and
// the way to free the handle differ.

import type { Messenger } from "./generated/messenger.js";
import type { Messenger as NativeMessenger } from "./generated/native/index";

export function messenger(native: NativeMessenger, run: <T>(use: () => T) => T): Messenger {
  const free = () => native.uniffiDestroy();
  return {
    changes: () => native.changes(),
    change: (name) => native.change(name),
    saved: () => run(() => native.saved()),
    learn: (account, standings) => run(() => native.learn(account, standings)),
    forget: (all) => native.forget(all),
    listed: (account) => run(() => native.listed(account)),
    prepare: (lastResort, now) => run(() => native.prepare(lastResort, now)),
    replaced: (now) => run(() => native.replaced(now)),
    create: (accounts, group, packages, now) =>
      run(() => native.create(accounts, group, packages, now)),
    replace: (old, without, accounts, group, packages, now) =>
      run(() => native.replace(old, without ?? undefined, accounts, group, packages, now)),
    request: (id) => run(() => native.request(id)),
    answered: (id, code, now) => run(() => native.answered(id, code ?? undefined, now)),
    devices: (id) => run(() => native.devices(id)),
    accounts: (id) => run(() => native.accounts(id)),
    missing: (id) => run(() => native.missing(id)),
    replaces: (id) => run(() => native.replaces(id)),
    addedBy: (id) => run(() => native.addedBy(id)),
    blamed: (id) => run(() => native.blamed(id)),
    invite: (id, accounts, packages, now) => run(() => native.invite(id, accounts, packages, now)),
    expel: (id, account, now) => run(() => native.expel(id, account, now)),
    leave: (id, now) => run(() => native.leave(id, now)),
    refresh: (id, packages, now) => run(() => native.refresh(id, packages, now)),
    process: (entry, tree, now) => run(() => native.process(entry, tree ?? undefined, now)),
    encrypt: (id, message, text, to, account, now) =>
      run(() => native.encrypt(id, message, text, to ?? undefined, account ?? undefined, now)),
    enclose: (mediaType, photo) => run(() => native.enclose(mediaType, Uint8Array.from(photo))),
    reveal: (photo, sealed) => run(() => native.reveal(photo, Uint8Array.from(sealed))),
    attach: (id, message, photo, caption, now) =>
      run(() => native.attach(id, message, photo, caption, now)),
    plaintext: (message, text, to, account) =>
      run(() => native.plaintext(message, text, to ?? undefined, account ?? undefined)),
    encryptName: (id, message, name, now) => run(() => native.encryptName(id, message, name, now)),
    checkName: (name) => run(() => native.checkName(name)),
    check: (text) => run(() => native.check(text)),
    sealLines: (lines) => run(() => native.sealLines(lines)),
    openLines: (part, sealed) => run(() => native.openLines(part, Uint8Array.from(sealed))),
    writeIndex: (index) => run(() => native.writeIndex(index)),
    readIndex: (payload) => run(() => native.readIndex(Uint8Array.from(payload))),
    hide: (name) => native.hide(name),
    seal: (name, text) => run(() => native.seal(name, text)),
    unseal: (name, sealed) => run(() => native.unseal(name, Uint8Array.from(sealed))),
    free,
    [Symbol.dispose]: free,
  };
}
