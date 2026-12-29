// The page for somebody who can sign in with nothing, with the hub's answers
// in place of the hub. The browser suite goes the whole way against a real one.

import type { OwnWayBack } from "@whitespace/crypto";
import * as core from "@whitespace/crypto";
import { fireEvent, screen } from "expo-router/testing-library";
import { AccessibilityInfo } from "react-native";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { type Found, type WayBackApi, wayBackOf } from "../wayBack/api";
import { WayBackScreen } from "../wayBack/WayBackScreen";

const [MINE, OFF, TAKEN] = ["aa".repeat(16), "bb".repeat(16), "cc".repeat(16)] as const;
const TIMES = {
  startedAt: core.unixSeconds(1_800_000_000),
  opensAt: core.unixSeconds(1_801_209_600),
  endsAt: core.unixSeconds(1_803_801_600),
};
const FOUND: Found[] = [
  { account: MINE, handle: "mira", way_back: true, running: false },
  { account: OFF, handle: "band", way_back: false, running: false },
  { account: TAKEN, handle: null, way_back: true, running: true },
];

async function open(own: OwnWayBack[] = [], over: Partial<WayBackApi> = {}) {
  const did: unknown[] = [];
  const ok = <T,>(value: T) => ({ ok: true, value }) as const;
  const api: WayBackApi = {
    list: async () => ok([...own]),
    askCode: async (...asked) => {
      did.push(["askCode", ...asked]);
      return ok(null);
    },
    accounts: async () => ok(FOUND),
    sendLinks: async (proof) => {
      did.push(["sendLinks", proof]);
      return ok(FOUND);
    },
    begin: async ({ account, handle = null }, proof) => {
      did.push(["begin", account, proof]);
      own.push({ account, handle, times: TIMES });
      return ok("began");
    },
    read: async (account) => ok(own.find((one) => one.account === account)?.times ?? null),
    forget: async (account) => {
      did.push(["forget", account]);
      own.splice(0);
      return ok(null);
    },
    ...over,
  };
  await renderScreens(memoryApi().api, {
    index: () => <WayBackScreen api={api} onBack={() => {}} />,
  });
  return did;
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

/** Goes to the accounts that have the address. */
async function prove() {
  await press("I have none of these");
  await fireEvent.changeText(screen.getByLabelText("Your email address"), " mira@mail.example ");
  await press("Send a code");
  await fireEvent.changeText(await screen.findByLabelText("Code of 8 digits"), "1234 5678");
  await press("Continue");
  await screen.findByText("Which account is yours?");
}
const PROOF = { address: "mira@mail.example", code: "12345678" };

it("asks for the account only after it said what comes back and what does not", async () => {
  const did = await open();
  await prove();
  expect(did).toEqual([["askCode", PROOF.address, "en"]]);
  expect(screen.getByText(/^This address does not open this account/)).toBeOnTheScreen();
  await press("This is mine");
  expect(
    await screen.findByText(/What does not come back: your private messages/),
  ).toBeOnTheScreen();
  expect(did).toHaveLength(1);

  await press("Ask for this account");
  await screen.findByText(/^On January 15, 2027 .*You can go on from January 29, 2027/);
  // Whoever waits needs to know it more than whoever asks.
  expect(screen.getByText(/^Keep this app\./)).toBeOnTheScreen();
  expect(did.slice(1)).toEqual([["begin", MINE, PROOF]]);
});

it("moves the screen reader to each step, also on the way back and once one is removed", async () => {
  await open([{ account: OFF, handle: "band", times: null }], {
    read: async () => ({ ok: true, value: null }),
  });
  await press("Ask for another account");
  await prove();
  await press("This is mine");
  const moved = jest.spyOn(AccessibilityInfo, "sendAccessibilityEvent");
  for (const [button, next] of [
    ["Back", "Which account is yours?"],
    ["This is mine", "What does not come back: your private messages"],
    ["Ask for this account", "No request for"],
    ["Remove from this device", "First look for a quicker way"],
  ] as const) {
    moved.mockClear();
    const [first] = screen.getAllByRole("button", { name: button });
    if (first === undefined) throw new Error(button);
    await fireEvent.press(first);
    await screen.findAllByText(new RegExp(`^${next}`));
    expect([button, moved.mock.calls.length]).toEqual([button, 1]);
  }
  moved.mockRestore();
});

it("sends the link again for an account that somebody else asked for, and begins nothing", async () => {
  let runs = false;
  const did = await open([], {
    sendLinks: async () => ({
      ok: true,
      value: FOUND.map((one) => ({ ...one, running: runs && one.running })),
    }),
  });
  await prove();
  await press("Send the link again");
  // The other one ended meanwhile, so the person can have both accounts.
  expect(await screen.findAllByRole("button", { name: "This is mine" })).toHaveLength(2);
  await press("Back");
  await press("Continue");
  runs = true;
  await press("Send the link again");
  await screen.findByText(/The email with the link that stops their request is on its way/);
  expect(did.map((one) => Array.isArray(one) && one[0])).not.toContain("begin");
});

it("says that the storage does not work, and goes on once it does", async () => {
  let works = false;
  const fails = async () => {
    if (!works) throw Object.assign(new Error("full"), { name: "StorageError" });
  };
  const store = new core.MemorySecretStore();
  const answers: Record<string, unknown> = {
    "/identity/email-requests": null,
    "/identity/recovery-accounts": { accounts: FOUND },
  };
  const api = wayBackOf(
    {
      fetch: async (url) => {
        const body = answers[new URL(url).pathname] ?? null;
        return body === null ? new Response(null, { status: 202 }) : Response.json(body);
      },
      core: {
        ...core,
        waysBack: async (from) => {
          await fails();
          return core.waysBack(from);
        },
        beginWayBack: async () => {
          await fails();
          return { ok: true, times: TIMES };
        },
      },
    },
    await core.loadCrypto(),
    { baseUrl: "http://127.0.0.1:1", hubRootKey: new Uint8Array(), store },
  );
  await renderScreens(memoryApi().api, {
    index: () => <WayBackScreen api={api} onBack={() => {}} />,
  });
  await screen.findByText(/^This device's storage did not work/);
  works = true;
  await press("Try again");
  await prove();
  await press("This is mine");
  works = false;
  await press("Ask for this account");
  await screen.findByText(/^This device's storage did not work/);
  expect(screen.getByRole("button", { name: "Back" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Ask for this account" })).toBeEnabled();
});

it("goes back to the address when the code ended while the person read", async () => {
  await open([], {
    begin: async () => ({ ok: false, problem: { kind: "email", why: "code_over" } }),
  });
  await prove();
  await press("This is mine");
  await press("Ask for this account");
  expect(await screen.findByText(/^This code does not count any more/)).toBeOnTheScreen();
  expect(screen.getByLabelText("Your email address")).toHaveDisplayValue(" mira@mail.example ");
});

it("says that a request is over, and forgets it at a press and not before", async () => {
  const did = await open([{ account: MINE, handle: "mira", times: TIMES }], {
    read: async () => ({ ok: true, value: null }),
  });
  await screen.findByText(/^No request for .*mira.* is running from this device/);
  expect(did).toEqual([]);
  await press("Remove from this device");
  expect(await screen.findByRole("button", { name: "I have none of these" })).toBeOnTheScreen();
  expect(did).toEqual([["forget", MINE]]);
});
