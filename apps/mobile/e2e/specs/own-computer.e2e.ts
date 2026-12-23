// The way to connect a computer for one's photos, in a build that has it
// open. The test hub checks no computer, so none can connect here: the
// refusal and the disconnection are the hub's own answers, and the spec
// answers in its place where a computer is connected.

import { expect, test } from "../fixtures";
import { openApp, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ ownComputer: true });

const PROVIDER = "8445f92f605ab059".repeat(4);
const ADDRESS = "https://photos.example.com";

/** A whole connect code without a signature. */
function codeFor(hub: string, account: string): string {
  const payload = Buffer.concat([
    Buffer.from(`01${hub}${account}`, "hex"),
    Buffer.from([ADDRESS.length]),
    Buffer.from(ADDRESS),
    Buffer.alloc(9),
  ]);
  const length = Buffer.alloc(4);
  length.writeUInt32BE(payload.length);
  const head = Buffer.concat([Buffer.from("wssp\x01\x06"), Buffer.from(PROVIDER, "hex"), length]);
  const signatureAndKey = Buffer.alloc(3310 + 1953);
  return Buffer.concat([head, payload, signatureAndKey]).toString("base64url");
}

test("a person connects a computer for their photos, sees it on the footprint and disconnects it @desktop", async ({
  page,
  shoot,
}) => {
  test.slow();
  const check = async (screen: string) => {
    await shoot(page, screen);
    await walkScreen(page, screen);
    await expectAccessible(page, screen);
    await expectNoHorizontalOverflow(page, screen);
  };
  const button = (id: Parameters<typeof text>[0]) =>
    page.getByRole("button", { name: text(id), exact: true });
  await signedInAccount(page);
  await openApp(page, "/account");
  await page.getByRole("link", { name: text("computer.link") }).click();
  const command = await page.getByText(/^ws-node --connect/).textContent();
  const [hub = "", account = ""] = command?.match(/\b[0-9a-f]{32,64}\b/g) ?? [];
  const code = codeFor(hub, account);
  // What a terminal shows: the code, then what ws-node says beside it.
  await page
    .getByTestId("connect-code")
    .fill(`${code}\nws-node: this node now serves the account ${account}. Paste the code.`);
  await expect(page.getByTestId("connect-names")).toContainText(ADDRESS);
  await check("a code to connect");
  await button("computer.connect").click();
  await expect(page.getByTestId("photo-computer-problem")).toContainText(
    text("computer.error.later"),
  );
  await check("a refused code");

  const node = {
    provider_id: PROVIDER,
    base_url: ADDRESS,
    connected_at: 1_800_000_000,
    answered_at: 1_800_100_000,
    answering: true,
    refused_until: 1_800_600_000,
  };
  const { promise: held, resolve: release } = Promise.withResolvers<void>();
  await page.route("**/media/nodes", async (route) => {
    const method = route.request().method();
    if (method === "DELETE") return route.continue();
    if (method === "GET") return route.fulfill({ json: { node } });
    expect(route.request().postDataJSON()).toEqual({ code });
    await held;
    return route.fulfill({ json: node });
  });
  await button("computer.connect").click();
  await expect(page.getByText(text("computer.connecting"))).toBeVisible();
  release();
  const state = page.getByTestId("photo-computer-state");
  await expect(state).toContainText("8445 f92f 605a b059");
  await check("a connected computer");

  await openApp(page, "/footprint");
  await expect(page.getByTestId("footprint-computer")).toContainText(ADDRESS);
  await check("the footprint beside a computer");

  await openApp(page, "/photo-computer");
  await button("computer.disconnect").click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await check("the question before disconnecting");
  await button("computer.disconnect").click();
  await expect(page.getByTestId("connect-code")).toBeVisible();
  await expect(state).toHaveCount(0);
});
