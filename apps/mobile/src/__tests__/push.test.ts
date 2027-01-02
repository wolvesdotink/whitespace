// Whether this browser is told of a sign-in: the person's choice, the
// browser's subscription and the hub's target stay in line, whatever failed
// or changed between two checks.

import {
  GOOGLE,
  type News,
  type PushPlatform,
  type PushState,
  PushStore,
  type PushTexts,
  type PushWay,
} from "../push/push";
import { webPush } from "../push/webPush";
import type { AccountApi, Outcome } from "../session/controller";
import { memoryApi } from "../testing/memoryApi";

const TEXTS: PushTexts = {
  signIn: { title: "sign-in", body: "b", opens: "/inbox" },
  news: { title: "news", body: "b", opens: "/inbox" },
};
const LOST = { ok: false, problem: { kind: "unreachable" } } as const;

type Target = Parameters<AccountApi["registerPush"]>[0];

/** One device and its hub. A test changes them as time does between two checks. */
function world(kind: Target["kind"] = "web", ways?: PushWay[]) {
  const { api: base } = memoryApi();
  const w = {
    permission: "default" as Awaited<ReturnType<PushPlatform["permission"]>>,
    /** What the person answers the browser's question. */
    answer: "granted" as NotificationPermission,
    asked: 0,
    serviceDown: false,
    /** The browser cannot end a subscription. */
    stuck: false,
    subscription: null as string | null,
    fresh: ["https://push.example/1", "https://push.example/2"],
    key: "key" as string | null,
    kinds: ["web", "apple", "google", "unified_push"],
    /** The ways of an Android phone, and the picked one. */
    ways: ways ?? [],
    picked: GOOGLE,
    /** The hub's key that a subscription was made for. */
    signed: null as string | null,
    target: null as string | null,
    taken: null as Target | null,
    takes: true,
    /** What the account chose, and what this browser shows and opens. */
    news: { when: "off" } as News,
    messages: false,
    title: null as string | null,
    opens: null as string | null,
    /** The next answer of the hub, in place of its own, though it did as asked. */
    lost: null as "readPush" | "registerPush" | "removePush" | null,
  };
  const answer = <T>(from: typeof w.lost, value: T): Outcome<T> => {
    if (w.lost !== from) return { ok: true, value };
    w.lost = null;
    return LOST;
  };
  const kindNow = () => (ways === undefined || w.picked === GOOGLE ? kind : "unified_push");
  const push: PushPlatform = {
    get kind() {
      return kindNow();
    },
    ...(ways && {
      choice: {
        ways: async () => w.ways,
        picked: () => w.picked,
        pick: async (way: string) => {
          w.picked = way;
        },
      },
    }),
    permission: async () => w.permission,
    ask: async () => {
      w.asked += 1;
      if (w.permission !== "unsupported") w.permission = w.answer;
      return w.permission === "granted";
    },
    subscribe: async (key, words) => {
      if (w.serviceDown) throw new Error("push service not available");
      w.signed = key;
      [w.title, w.opens] = [words.title, words.opens];
      w.subscription ??= w.fresh.shift() ?? "";
      return w.subscription;
    },
    end: async () => {
      if (w.stuck) throw new Error("the subscription stays");
      w.subscription = null;
    },
    listen: () => () => {},
  };
  const api: AccountApi = {
    ...base,
    push,
    readPush: async () =>
      answer("readPush", {
        kinds: w.kinds,
        application_server_key: w.key,
        registered: w.target === null ? null : kindNow(),
        news: w.news,
        messages: w.messages,
        quiet_hours: { when: "off" },
      }),
    registerPush: async (target) => {
      if (w.takes) [w.target, w.taken] = [w.subscription, target];
      return answer("registerPush", w.takes);
    },
    removePush: async () => {
      w.target = null;
      return answer("removePush", null);
    },
    chooseNews: async (news) => {
      w.news = news;
      return { ok: true, value: news };
    },
    chooseMessages: async (on) => {
      w.messages = on;
      return { ok: true, value: on };
    },
  };
  /** The next start of the app: a new store over the same browser and hub. */
  const start = async () => {
    const store = new PushStore(api);
    await store.check(TEXTS);
    return store;
  };
  return { w, start };
}

const kind = (store: PushStore): PushState["kind"] => store.getSnapshot().state.kind;

async function turnedOn() {
  const { w, start } = world();
  const store = await start();
  await store.press("turn_on", TEXTS);
  expect([kind(store), w.target]).toEqual(["on", "https://push.example/1"]);
  return { w, start, store };
}

it("asks for the permission only in a press, and offers the push until the person answers", async () => {
  const { w, start } = world();
  const store = await start();
  expect(store.getSnapshot()).toMatchObject({ state: { kind: "off" }, offered: true });
  expect([w.asked, w.subscription]).toEqual([0, null]);
  await store.press("turn_off", TEXTS);
  expect(store.getSnapshot().offered).toBe(false);
  expect((await start()).getSnapshot()).toMatchObject({ state: { kind: "off" }, offered: false });
  expect(w.asked).toBe(0);
});

it("leads to the home screen until the person answers, unless the hub sends no push", async () => {
  const { w, start } = world();
  w.permission = "home_screen";
  const store = await start();
  expect(store.getSnapshot()).toMatchObject({ state: { kind: "home_screen" }, offered: true });
  await store.press("turn_off", TEXTS);
  expect(store.getSnapshot()).toMatchObject({ state: { kind: "home_screen" }, offered: false });
  w.key = null;
  expect(kind(await start())).toBe("no_key");
});

it.each<[string, (w: ReturnType<typeof world>["w"]) => void, PushState["kind"]]>([
  ["the person says no", (w) => (w.answer = "denied"), "denied"],
  ["the browser takes no push", (w) => (w.permission = "unsupported"), "unsupported"],
  ["the hub has no key", (w) => (w.key = null), "no_key"],
  ["the browser gives no subscription", (w) => (w.serviceDown = true), "refused"],
  ["the hub does not send to the service", (w) => (w.takes = false), "refused"],
  ["the hub does not answer", (w) => (w.lost = "readPush"), "failed"],
])("never says that it is on when %s", async (_, change, expected) => {
  const { w, start } = world();
  const store = await start();
  change(w);
  await store.press("turn_on", TEXTS);
  expect([kind(store), w.target]).toEqual([expected, null]);
});

it.each<[string, (w: ReturnType<typeof world>["w"]) => void]>([
  ["the browser changed the subscription", (w) => (w.subscription = "https://push.example/new")],
  ["the browser dropped the subscription", (w) => (w.subscription = null)],
  ["the hub ended the target", (w) => (w.target = null)],
])("registers again when %s", async (_, change) => {
  const { w, start } = await turnedOn();
  change(w);
  expect(kind(await start())).toBe("on");
  expect(w.target).not.toBeNull();
  expect(w.target).toBe(w.subscription);
});

it.each([
  ["apple", { kind: "apple", token: "00fc" }],
  ["google", { kind: "google", installation_id: "00fc" }],
] as const)("registers a phone as %s, and only where the hub sends to it", async (kind_, taken) => {
  const { w, start } = world(kind_);
  // A phone needs no key of the hub.
  [w.key, w.fresh] = [null, ["00fc"]];
  const store = await start();
  await store.press("turn_on", TEXTS);
  expect([kind(store), w.taken]).toEqual(["on", taken]);
  w.kinds = ["web"];
  expect(kind(await start())).toBe("no_key");
  expect([w.target, w.subscription]).toEqual([null, null]);
});

const WAYS = [
  { id: "org.example.distributor", name: "Distributor" },
  { id: GOOGLE, name: "" },
];

it("registers an Android phone only through the way that the person picked", async () => {
  const { w, start } = world("google", WAYS);
  const store = await start();
  expect(store.getSnapshot()).toMatchObject({ state: { kind: "off" }, ways: WAYS });
  expect([w.subscription, w.target]).toEqual([null, null]);
  await store.press("turn_on", TEXTS, "org.example.distributor");
  expect([kind(store), w.signed]).toEqual(["on", "key"]);
  expect(w.taken).toEqual({ kind: "unified_push", endpoint: "https://push.example/1" });
});

it.each<[string, (w: ReturnType<typeof world>["w"]) => void]>([
  ["its app is gone", (w) => (w.ways = WAYS.slice(1))],
  ["it ended the registration", (w) => (w.picked = "ended")],
  ["the hub heard that its address is gone", (w) => (w.target = null)],
])("says that the picked distributor ended when %s, and registers nowhere", async (_, end) => {
  const { w, start } = world("google", WAYS);
  await (await start()).press("turn_on", TEXTS, "org.example.distributor");
  end(w);
  // Each start of the app says so, until the person chooses.
  for (const store of [await start(), await start()]) {
    expect(store.getSnapshot()).toMatchObject({ state: { kind: "ended" }, offered: true });
    expect([w.subscription, w.target]).toEqual([null, null]);
  }
  const store = await start();
  await store.press("turn_on", TEXTS, GOOGLE);
  expect([kind(store), w.taken?.kind]).toEqual(["on", "google"]);
});

it("offers the push to a phone that has no way yet, where the hub sends to distributors", async () => {
  const { w, start } = world("google", []);
  w.permission = "unsupported";
  const offer = { state: { kind: "off" }, offered: true, ways: [] };
  expect((await start()).getSnapshot()).toMatchObject(offer);
  w.kinds = ["google"];
  expect(kind(await start())).toBe("unsupported");
});

it.each([
  ["turned off", "off"],
  ["on", "ended"],
] as const)("leads to Google when the hub gives up a distributor that is %s", async (was, then) => {
  const { w, start } = world("google", WAYS);
  const first = await start();
  await first.press("turn_on", TEXTS, "org.example.distributor");
  if (was === "turned off") await first.press("turn_off", TEXTS);
  [w.kinds, w.key] = [["google"], null];
  const store = await start();
  expect([kind(store), w.target]).toEqual([then, null]);
  await store.press("turn_on", TEXTS);
  expect([kind(store), w.taken?.kind]).toEqual(["on", "google"]);
});

it.each<[string, PushWay[], Target["kind"][], PushState["kind"], PushState["kind"]]>([
  ["Google, which the phone has not", WAYS.slice(0, 1), ["google"], "unsupported", "unsupported"],
  ["nothing", WAYS, [], "no_key", "no_key"],
  ["Google, which the phone has", WAYS, ["google"], "ended", "denied"],
])(
  "says what is left where the hub sends through %s alone",
  async (_, ways, kinds, then, denied) => {
    const { w, start } = world("google", ways);
    await (await start()).press("turn_on", TEXTS, "org.example.distributor");
    [w.kinds, w.key] = [kinds, null];
    w.permission = "denied";
    expect(kind(await start())).toBe(denied);
    w.permission = "granted";
    const store = await start();
    expect(store.getSnapshot()).toMatchObject({ state: { kind: then }, offered: then === "ended" });
    expect([w.target, w.subscription]).toEqual([null, null]);
  },
);

it("says that Google's way ended when the hub sends through distributors alone", async () => {
  const { w, start } = world("google", WAYS);
  await (await start()).press("turn_on", TEXTS, GOOGLE);
  w.kinds = ["web", "unified_push"];
  expect((await start()).getSnapshot()).toMatchObject({
    state: { kind: "ended" },
    ways: WAYS.slice(0, 1),
  });
});

it.each([
  ["a distributor", "org.example.distributor", "ended"],
  ["Google", GOOGLE, "unsupported"],
])("leads to the phone's settings before another way when %s is gone", async (_, way, then) => {
  const { w, start } = world("google", WAYS);
  await (await start()).press("turn_on", TEXTS, way);
  [w.ways, w.permission] = [WAYS.filter(({ id }) => id !== way), "denied"];
  expect(kind(await start())).toBe("denied");
  w.permission = "granted";
  expect(kind(await start())).toBe(then);
});

it("keeps what the person wants while Google's services are away for a moment", async () => {
  const { w, start } = world("google", WAYS);
  await (await start()).press("turn_on", TEXTS, GOOGLE);
  w.ways = WAYS.slice(0, 1);
  expect(kind(await start())).toBe("unsupported");
  w.ways = WAYS;
  expect(kind(await start())).toBe("on");
});

it("ends the target and the subscription when turned off, also after a lost answer", async () => {
  const { w, start, store } = await turnedOn();
  w.lost = "readPush";
  await store.press("turn_off", TEXTS);
  expect([kind(store), w.target]).toEqual(["failed", "https://push.example/1"]);
  expect(kind(await start())).toBe("off");
  expect([w.target, w.subscription]).toEqual([null, null]);
});

it("shows the words that go with what the account chose, on this device or another", async () => {
  const { w, start, store } = await turnedOn();
  expect(w.title).toBe("sign-in");
  await store.chooseNews({ when: "as_it_happens" }, TEXTS);
  await store.check(TEXTS);
  expect(w.title).toBe("news");
  w.news = { when: "off" };
  await start();
  expect(w.title).toBe("sign-in");
  // Messages have the words of news, which name no cause.
  await store.chooseMessages(true, TEXTS);
  await store.check(TEXTS);
  expect([w.title, w.opens]).toEqual(["news", "/your-messages"]);
});

it("ends what the browser no longer shows, and what another account left", async () => {
  const { w, start } = await turnedOn();
  w.permission = "denied";
  expect(kind(await start())).toBe("denied");
  expect([w.target, w.subscription]).toEqual([null, null]);
  const next = world();
  next.w.subscription = "https://push.example/former";
  await next.start();
  expect(next.w.subscription).toBeNull();
});

it("ends the target also when the browser cannot end its subscription", async () => {
  const { w, store } = await turnedOn();
  w.stuck = true;
  await store.press("turn_off", TEXTS);
  expect([kind(store), w.target]).toEqual(["off", null]);
});

it("closes the notifications it still shows when the subscription ends", async () => {
  const shown = [{ close: () => shown.pop() }];
  const registration = {
    getNotifications: async () => [...shown],
    pushManager: { getSubscription: async () => null },
  };
  await inBrowser(
    {
      navigator: { serviceWorker: { getRegistration: async () => registration } },
      window: { PushManager: true, Notification: true },
    },
    () => webPush().end(),
  );
  expect(shown).toEqual([]);
});

it.each([
  ["a tab on an iPhone", { standalone: false, maxTouchPoints: 5 }, "home_screen"],
  [
    "the home screen of an iPhone without pushes",
    { standalone: true, maxTouchPoints: 5 },
    "unsupported",
  ],
  ["a tab on a Mac", { standalone: false, maxTouchPoints: 0 }, "unsupported"],
  ["another browser without pushes", { maxTouchPoints: 5 }, "unsupported"],
])("sends to the home screen only where that helps: %s", async (_, navigator, expected) => {
  const permissionIn = (window: object) =>
    inBrowser({ navigator, window }, () => webPush().permission());
  expect(await permissionIn({ isSecureContext: true })).toBe(expected);
  expect(await permissionIn({ isSecureContext: false })).toBe("unsupported");
});

/** Runs `use` with the globals of `page`. */
async function inBrowser(page: { navigator: object; window: object }, use: () => unknown) {
  const before = Object.getOwnPropertyDescriptors(globalThis);
  for (const [name, value] of Object.entries(page)) {
    Object.defineProperty(globalThis, name, { value, configurable: true });
  }
  try {
    return await use();
  } finally {
    Object.defineProperty(globalThis, "navigator", before.navigator);
    Object.defineProperty(globalThis, "window", before.window);
  }
}
