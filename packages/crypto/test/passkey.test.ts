import {
  browserPasskeys,
  nativePasskeys,
  type PasskeyModule,
  passkeyHost,
  passkeyQuestion,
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
  const came = secret.slice();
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
        return { id, account, secret: came };
      },
      close: () => {},
    },
    "app.example",
  );
  expect(await phone.create({ account, name: "ada", existing: [id] })).toEqual({
    ok: true,
    id,
    secret: null,
  });
  expect(await phone.open([id])).toEqual({ ok: true, id, account, secret });
  // Whoever gets the answer wipes it, so nothing is left in the bytes of the module.
  expect(came).toEqual(new Uint8Array(32));
  // No passkey among none. Without this rule a browser would offer any of the host.
  expect(await phone.open([])).toEqual({ ok: false, reason: "dismissed" });
  const input = new TextEncoder().encode("whitespace/identity/v1/opener");
  expect(asked).toEqual([input, input]);
});

test("a phone says why there is no secret, and a provider's half answer counts as none", async () => {
  const phone = (open: () => ReturnType<PasskeyModule["open"]>) =>
    nativePasskeys({ create: open, open, close: () => {} }, "app.example").open();
  expect(await phone(async () => ({ reason: "dismissed" }))).toEqual({
    ok: false,
    reason: "dismissed",
  });
  expect(await phone(async () => ({ id, account, secret: id.slice() }))).toEqual({
    ok: false,
    reason: "no_secret",
  });
  expect(await phone(() => Promise.reject(new Error("no window")))).toEqual({
    ok: false,
    reason: "failed",
  });
});

function later<T>() {
  let resolve = (_: T) => {};
  const promise = new Promise<T>((give) => {
    resolve = give;
  });
  return { promise, resolve };
}

test("a question that the app closes is over at once, and its late answer opens nothing", async () => {
  let ended = 0;
  const { question, asking } = passkeyQuestion(() => ended++);
  const heard: boolean[] = [];
  question.subscribe(() => heard.push(question.isOpen()));
  question.close();
  expect([ended, heard]).toEqual([0, []]);

  type Used = { readonly secret: Uint8Array };
  const late = later<Used>();
  const first = asking(() => late.promise);
  expect(question.isOpen()).toBe(true);
  question.close();
  expect(await first).toEqual({ ok: false, reason: "dismissed" });
  expect([ended, heard]).toEqual([1, [true, false]]);

  // The next question stays open while the answer to the first one comes in.
  const next = later<Used>();
  const second = asking(() => next.promise);
  const dropped = { secret: secret.slice() };
  late.resolve(dropped);
  await late.promise;
  expect(dropped.secret).toEqual(new Uint8Array(32));
  expect(question.isOpen()).toBe(true);
  next.resolve({ secret });
  expect(await second).toEqual({ secret });
  expect([ended, heard]).toEqual([1, [true, false, true, false]]);
});

test("a new question ends the one before it, and what was asked first is not done", async () => {
  let ended = 0;
  const { question, asking } = passkeyQuestion(() => ended++);
  const [before, after] = [later<object>(), later<object>()];
  const first = asking(() => before.promise);
  const second = asking(() => {
    // The sheet of the first is closed before this one opens.
    expect(ended).toBe(1);
    return after.promise;
  });
  expect(await first).toEqual({ ok: false, reason: "dismissed" });
  question.close();
  expect(await second).toEqual({ ok: false, reason: "dismissed" });
  expect(ended).toBe(2);
});
