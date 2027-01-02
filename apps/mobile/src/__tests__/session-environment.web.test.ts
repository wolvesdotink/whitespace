// What the web build's session starts from, in a DOM. The page decides:
// a browser without IndexedDB or a build without a hub holds no account.

import { loadCrypto } from "@whitespace/crypto";
import { IDBFactory } from "fake-indexeddb";
import { askToPersist, broadcastChannel, defaultEnvironment } from "../session/environment";

// The build inlines EXPO_PUBLIC_ variables when it bundles, so the test
// sets the settings the build would have read.
let mockSettings: { url?: string; rootKey?: string } = {};
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => mockSettings,
}));

let mockOffered = false;
jest.mock("../recordings/offered", () => ({
  get RECORDINGS_OFFERED() {
    return mockOffered;
  },
}));

let hubRootKey: string;

beforeAll(async () => {
  const crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = Buffer.from(root.verifyingKey).toString("base64url");
  root.dispose();
});

afterEach(() => {
  mockSettings = {};
  delete (globalThis as { indexedDB?: unknown }).indexedDB;
});

it("reports a browser without IndexedDB", () => {
  expect(defaultEnvironment()).toEqual({ kind: "unavailable", reason: "no_storage" });
});

it("says that a browser is too old when it refuses to start a module, as Safari 15 does under the policy", () => {
  (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
  mockSettings = { url: "/", rootKey: hubRootKey };
  const refuse = jest.spyOn(WebAssembly, "Instance").mockImplementation(() => {
    throw new WebAssembly.CompileError("Refused to create a WebAssembly object");
  });
  expect(defaultEnvironment()).toEqual({ kind: "unavailable", reason: "old_browser" });
  refuse.mockRestore();
  expect(defaultEnvironment().kind).toBe("available");
});

it("reports a build without a hub", () => {
  (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
  mockSettings = { rootKey: hubRootKey };
  expect(defaultEnvironment()).toEqual({ kind: "unavailable", reason: "no_hub" });
});

it("uses the page's own origin for a hub at /, which the dev server forwards", () => {
  (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
  mockSettings = { url: "/", rootKey: hubRootKey };
  const environment = defaultEnvironment();
  expect(environment).toMatchObject({
    kind: "available",
    hub: { baseUrl: location.origin, allowCleartextSigning: true },
  });
});

it.each([
  ["on the host of its passkeys", "http://localhost", true, true],
  ["on another host, where a browser refuses each one", "https://app.example.org", true, false],
  ["in a browser without any", "http://localhost", false, false],
  ["in a browser that cannot keep its tabs apart", "http://localhost", true, false, null],
  ["in one whose locks cannot be asked for", "http://localhost", true, false, {}],
])("offers passkeys %s: %s, %s, %s", (_, url, knows, offered, locks = { request: () => {} }) => {
  Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: url });
  Object.assign(globalThis, {
    indexedDB: new IDBFactory(),
    PublicKeyCredential: knows ? class {} : undefined,
  });
  if (locks) Object.assign(navigator, { locks });
  else Reflect.deleteProperty(navigator, "locks");
  mockSettings = { url: "/", rootKey: hubRootKey };
  const environment = defaultEnvironment();
  expect(environment.kind === "available" && environment.passkeys !== undefined).toBe(offered);
});

it("offers videos and sound in a post only in a build that asks for it", () => {
  (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
  mockSettings = { url: "/", rootKey: hubRootKey };
  expect(jest.requireActual("../recordings/offered").RECORDINGS_OFFERED).toBe(false);
  expect(defaultEnvironment()).not.toHaveProperty("recordings");
  mockOffered = true;
  expect(defaultEnvironment()).toHaveProperty("recordings");
  mockOffered = false;
});

it("refuses a cleartext hub that is not on this machine", () => {
  (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
  mockSettings = { url: "http://hub.example", rootKey: hubRootKey };
  expect(defaultEnvironment()).toEqual({ kind: "unavailable", reason: "no_hub" });
});

describe("keeping the storage", () => {
  it("says the browser keeps it when persist agrees", async () => {
    const persist = jest.fn(async () => true);
    expect(await askToPersist({ persist, persisted: async () => true })).toBe(true);
    expect(persist).toHaveBeenCalledTimes(1);
  });

  it("asks whether the storage is kept when persist says no", async () => {
    expect(await askToPersist({ persist: async () => false, persisted: async () => false })).toBe(
      false,
    );
    // Some browsers keep it without granting the request.
    expect(await askToPersist({ persist: async () => false, persisted: async () => true })).toBe(
      true,
    );
  });

  it("cannot say without the API, or when it throws", async () => {
    expect(await askToPersist(undefined)).toBeNull();
    expect(
      await askToPersist({
        persist: () => Promise.reject(new Error("not allowed")),
        persisted: async () => false,
      }),
    ).toBeNull();
  });

  it("gives the environment a persist that asks the browser", async () => {
    (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
    mockSettings = { url: "/", rootKey: hubRootKey };
    const persist = jest.fn(async () => false);
    const persisted = jest.fn(async () => false);
    Object.defineProperty(navigator, "storage", {
      value: { persist, persisted },
      configurable: true,
    });
    const environment = defaultEnvironment();
    if (environment.kind !== "available") throw new Error("expected an environment");
    expect(await environment.persist?.()).toBe(false);
    // A browser keeps no words that were not sent.
    expect(environment.kept).toBeUndefined();
    expect(persist).toHaveBeenCalledTimes(1);
    expect(persisted).toHaveBeenCalledTimes(1);
  });
});

it("reads a small file that the person chooses, and never one that is too large", async () => {
  (globalThis as { indexedDB?: unknown }).indexedDB = new IDBFactory();
  mockSettings = { url: "/", rootKey: hubRootKey };
  const environment = defaultEnvironment();
  if (environment.kind !== "available") throw new Error("expected an environment");
  const arrayBuffer = jest.fn(async () => new Uint8Array([1, 2]).buffer);
  const choose = (event: string, files: object[]) => {
    const picked = environment.pickSmallFile?.(10);
    const input = document.querySelector("input[type=file]");
    if (input === null) throw new Error("no dialog");
    Object.defineProperty(input, "files", { value: files });
    input.dispatchEvent(new Event(event));
    return picked;
  };
  expect(await choose("change", [{ size: 11, arrayBuffer }])).toEqual(new Uint8Array());
  expect(arrayBuffer).not.toHaveBeenCalled();
  expect(await choose("change", [{ size: 10, arrayBuffer }])).toEqual(new Uint8Array([1, 2]));
  expect(await choose("cancel", [])).toBeNull();
});

describe("the channel between tabs", () => {
  it("reaches the other tab and not the one that posted", async () => {
    const { BroadcastChannel: NodeChannel } =
      jest.requireActual<typeof import("node:worker_threads")>("node:worker_threads");
    const original = (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel;
    (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel = NodeChannel;
    const a = broadcastChannel();
    const b = broadcastChannel();
    try {
      if (a === undefined || b === undefined) throw new Error("expected channels");
      const heardByA = jest.fn();
      const stopA = a.listen(heardByA);
      const heard = new Promise<unknown>((resolve) => {
        const stopB = b.listen((ended) => {
          stopB();
          resolve(ended);
        });
      });
      a.post("signed_out");
      expect(await heard).toBe("signed_out");
      stopA();
      expect(heardByA).not.toHaveBeenCalled();
    } finally {
      a?.close();
      b?.close();
      (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel = original;
    }
  });
});
