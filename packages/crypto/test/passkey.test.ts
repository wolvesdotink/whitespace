import { browserPasskeys, passkeyHost } from "../src/passkey.ts";

test("passkeys belong to the host of the web app, without its port, and to this machine without one", () => {
  expect(passkeyHost("https://app.example.org:8443/")).toBe("app.example.org");
  expect(passkeyHost(undefined)).toBe("localhost");
  expect(passkeyHost("")).toBe("localhost");
});

test("a browser without passkeys says so", async () => {
  expect(await browserPasskeys("localhost").open()).toEqual({ ok: false, reason: "unsupported" });
});
