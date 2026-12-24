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
    create: (account, packages, now) => run(() => native.create(account, packages, now)),
    request: (id) => run(() => native.request(id)),
    answered: (id, code, now) => run(() => native.answered(id, code ?? undefined, now)),
    devices: (id) => run(() => native.devices(id)),
    leave: (id, now) => run(() => native.leave(id, now)),
    refresh: (id, packages, now) => run(() => native.refresh(id, packages, now)),
    process: (entry, tree, now) => run(() => native.process(entry, tree ?? undefined, now)),
    encrypt: (id, message, text, to, account, now) =>
      run(() => native.encrypt(id, message, text, to ?? undefined, account ?? undefined, now)),
    plaintext: (message, text, to, account) =>
      run(() => native.plaintext(message, text, to ?? undefined, account ?? undefined)),
    check: (text) => run(() => native.check(text)),
    hide: (name) => native.hide(name),
    seal: (name, text) => run(() => native.seal(name, text)),
    unseal: (name, sealed) => run(() => native.unseal(name, Uint8Array.from(sealed))),
    free,
    [Symbol.dispose]: free,
  };
}
