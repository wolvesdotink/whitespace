// The one owner of this device's staff state. The stored key and staff id
// live in IndexedDB (`DeviceStore`); the restored key, the hub's answer to
// `GET /staff/me` and the client signed with both live here, and screens
// read them through `useDevice`. The answer is read each time the app
// opens, and again when a screen learns that it may be out of date, so a
// revoked key or a change of roles shows at the next open or sooner.

import type { components } from "@whitespace/api-client";
import { loadCrypto, StaffClient, type StaffKey, StaffOpsClient, toHex } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { endsSignIn, type Refusal, refusalOf } from "../staff/refusal";
import { parseStaffId, type StaffId } from "../staff/staffId";
import { buildHub, buildOps, type Hub } from "./hub";
import { DeviceStore } from "./store";

/** The hub's answer to `GET /staff/me`. */
export type Me = components["schemas"]["Me"];

export type Step =
  | { readonly kind: "loading" }
  /** The build names no usable hub, or the browser's storage or the client core failed. */
  | { readonly kind: "unavailable"; readonly reason: "no_hub" | "failed" }
  /** Step 1: no staff key on this device. */
  | { readonly kind: "no_key" }
  /** Step 2: a key, and no staff id the hub accepts with it, or none tried yet. */
  | {
      readonly kind: "staff_id";
      readonly keyText: string;
      /** The staff id last tried, to show again in the field. */
      readonly tried: string;
      /** `refusal.revoked` when a key that signed in before is no longer taken. */
      readonly refusal: Refusal | (AdminMessageId & "refusal.revoked") | null;
    }
  | {
      readonly kind: "signed_in";
      readonly me: Me;
      readonly client: StaffClient;
      /** The same signer's client of the operations service, or `null` when the build names none. */
      readonly ops: StaffOpsClient | null;
      /** The key id this device signs with, 64 lowercase hex digits. */
      readonly keyId: string;
      /** The hub, for its public routes and its root key. */
      readonly hub: Hub;
    };

/** A sentence for screen readers, with an id so the same sentence said twice is spoken twice. */
export interface Announcement {
  readonly id: number;
  readonly text: AdminMessageId;
}

interface DeviceContext {
  readonly step: Step;
  readonly announcement: Announcement | null;
  announce(text: AdminMessageId): void;
  makeKey(): Promise<void>;
  signIn(staffId: StaffId): Promise<void>;
  forget(): Promise<void>;
  /**
   * Reads `GET /staff/me` again with the signed-in client, after a change
   * of this member's own row or a refusal that says their roles or keys
   * changed. The member's roles update the signed-in step, and `not_staff`
   * leads back to step 2. Any other failure keeps the step, since the hub
   * checks every request anyway, and answers `false`: the screen is not
   * confirmed.
   */
  readMe(): Promise<boolean>;
}

const Context = createContext<DeviceContext | null>(null);

export function useDevice(): DeviceContext {
  const device = useContext(Context);
  if (device === null) throw new Error("useDevice needs a DeviceProvider above it");
  return device;
}

/** What the provider holds once the hub, the storage and the client core are there. */
interface Ready {
  readonly hub: Hub;
  readonly store: DeviceStore;
  readonly crypto: Awaited<ReturnType<typeof loadCrypto>>;
}

/** Reads `GET /staff/me` as `staffId`, signed with `key`. */
async function check(hub: Hub, key: StaffKey, staffId: string): Promise<Step> {
  const signer = key.staffSigner({ hubRootKey: hub.rootKey, staffId });
  const client = new StaffClient({
    baseUrl: hub.baseUrl,
    signer,
    allowCleartextSigning: hub.cleartext,
  });
  const opsAt = buildOps();
  const ops =
    opsAt === null
      ? null
      : new StaffOpsClient({
          baseUrl: opsAt.baseUrl,
          signer,
          allowCleartextSigning: opsAt.cleartext,
        });
  // Read before the answer: forgetting the device meanwhile disposes the key.
  const keyId = toHex(key.keyId);
  const keyText = key.verifyingKeyText;
  const me = await client.me();
  if (me.ok) return { kind: "signed_in", me: me.data, client, ops, keyId, hub };
  return {
    kind: "staff_id",
    keyText,
    tried: staffId,
    refusal: refusalOf(me.error),
  };
}

export function DeviceProvider({ children }: { children: ReactNode }) {
  const [step, setStep] = useState<Step>({ kind: "loading" });
  const [announcement, setAnnouncement] = useState<Announcement | null>(null);
  const ready = useRef<Ready | null>(null);
  const key = useRef<StaffKey | null>(null);
  // Counts the changes of the key. A sign-in that began under an earlier
  // key is dropped when its answer arrives.
  const keyChanges = useRef(0);
  const signedIn = useRef<Extract<Step, { kind: "signed_in" }> | null>(null);
  signedIn.current = step.kind === "signed_in" ? step : null;

  const announce = useCallback((text: AdminMessageId) => {
    setAnnouncement((last) => ({ id: (last?.id ?? 0) + 1, text }));
  }, []);

  useEffect(() => {
    const hub = buildHub();
    if (hub === null) {
      setStep({ kind: "unavailable", reason: "no_hub" });
      return;
    }
    const open = async (): Promise<Step> => {
      const store = new DeviceStore(indexedDB);
      const [crypto, device] = await Promise.all([loadCrypto(), store.read()]);
      ready.current = { hub, store, crypto };
      if (device.key === null) return { kind: "no_key" };
      let restored: StaffKey;
      try {
        restored = crypto.restoreStaffKey(device.key);
      } finally {
        device.key.fill(0);
      }
      key.current = restored;
      const staffId = parseStaffId(device.staffId ?? "");
      if (staffId === null) {
        return { kind: "staff_id", keyText: restored.verifyingKeyText, tried: "", refusal: null };
      }
      return check(hub, restored, staffId);
    };
    open().then(setStep, () => setStep({ kind: "unavailable", reason: "failed" }));
  }, []);

  /**
   * Runs a change of the stored state; a failure of the storage ends on
   * `unavailable`. Work that answers `null` was overtaken and changes
   * nothing.
   */
  const change = useCallback(async (work: (ready: Ready) => Promise<Step | null>) => {
    const current = ready.current;
    if (current === null) return;
    try {
      const next = await work(current);
      if (next !== null) setStep(next);
    } catch {
      setStep({ kind: "unavailable", reason: "failed" });
    }
  }, []);

  const makeKey = useCallback(
    () =>
      change(async ({ store, crypto }) => {
        keyChanges.current += 1;
        const made = crypto.generateStaffKey();
        const stored = made.exportForDeviceStorage();
        try {
          await store.saveKey(stored);
        } finally {
          stored.fill(0);
        }
        key.current?.dispose();
        key.current = made;
        announce("key.made");
        return { kind: "staff_id", keyText: made.verifyingKeyText, tried: "", refusal: null };
      }),
    [change, announce],
  );

  const signIn = useCallback(
    (staffId: StaffId) =>
      change(async ({ hub, store }) => {
        const held = key.current;
        if (held === null) return { kind: "no_key" };
        // The member can forget the device while the hub's answer is out.
        // That answer then signs nobody in and stores nothing.
        const began = keyChanges.current;
        const next = await check(hub, held, staffId);
        if (keyChanges.current !== began) return null;
        if (next.kind === "signed_in") {
          await store.saveStaffId(staffId);
          if (keyChanges.current !== began) return null;
          announce("signed_in");
        }
        return next;
      }),
    [change, announce],
  );

  const forget = useCallback(
    () =>
      change(async ({ store }) => {
        keyChanges.current += 1;
        await store.forget();
        key.current?.dispose();
        key.current = null;
        announce("forget.done");
        return { kind: "no_key" };
      }),
    [change, announce],
  );

  const readMe = useCallback(async () => {
    const held = key.current;
    const current = signedIn.current;
    if (held === null || current === null) return true;
    const began = keyChanges.current;
    // The same client, so a screen that reads with it is not read again.
    const me = await current.client.me();
    if (keyChanges.current !== began) return true;
    if (me.ok) {
      setStep({ ...current, me: me.data });
      return true;
    }
    if (!endsSignIn(refusalOf(me.error))) return false;
    setStep({
      kind: "staff_id",
      keyText: held.verifyingKeyText,
      tried: current.me.staff,
      refusal: "refusal.revoked",
    });
    return true;
  }, []);

  return (
    <Context.Provider value={{ step, announcement, announce, makeKey, signIn, forget, readMe }}>
      {children}
    </Context.Provider>
  );
}
