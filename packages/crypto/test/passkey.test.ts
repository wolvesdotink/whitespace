import {
  browserPasskeys,
  nativePasskeys,
  type PasskeyModule,
  passkeyHost,
} from "../src/passkey.ts";

test("passkeys belong to the host of the web app, without its port, and to this machine without one", () => {
  expect(passkeyHost("https://app.example.org:8443/")).toBe("app.example.org");
  expect(passkeyHost(undefined)).toBe("localhost");
  expect(passkeyHost("")).toBe("localhost");
});

test("a browser without passkeys says so", async () => {
  expect(await browserPasskeys("localhost").open()).toEqual({ ok: false, reason: "unsupported" });
});

const id = Uint8Array.of(1);
const account = Uint8Array.of(2);
const secret = new Uint8Array(32).fill(3);

test("a phone's passkey gives the same secret as in a browser: it is asked for the same input", async () => {
  const asked: Uint8Array[] = [];
  const phone = nativePasskeys(
    {
      create: async (host, forAccount, name, existing, input) => {
        expect([host, forAccount, name, existing]).toEqual(["app.example", account, "ada", [id]]);
        asked.push(input);
        return { id, account: null, secret: null };
      },
      open: async (host, ids, input) => {
        expect([host, ids]).toEqual(["app.example", [id]]);
        asked.push(input);
        return { id, account, secret };
      },
    },
    "app.example",
  );
  expect(await phone.create({ account, name: "ada", existing: [id] })).toEqual({
    ok: true,
    id,
    secret: null,
  });
  expect(await phone.open([id])).toEqual({ ok: true, id, account, secret });
  // No passkey among none. Without this rule a browser would offer any of the host.
  expect(await phone.open([])).toEqual({ ok: false, reason: "dismissed" });
  const input = new TextEncoder().encode("whitespace/identity/v1/opener");
  expect(asked).toEqual([input, input]);
});

test("a phone says why there is no secret, and a provider's half answer counts as none", async () => {
  const phone = (open: () => ReturnType<PasskeyModule["open"]>) =>
    nativePasskeys({ create: open, open }, "app.example").open();
  expect(await phone(async () => ({ reason: "dismissed" }))).toEqual({
    ok: false,
    reason: "dismissed",
  });
  expect(await phone(async () => ({ id, account, secret: id }))).toEqual({
    ok: false,
    reason: "no_secret",
  });
  expect(await phone(() => Promise.reject(new Error("no window")))).toEqual({
    ok: false,
    reason: "failed",
  });
});
