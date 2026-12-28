// The hub's payment provider: its pages and its controls. It runs only on a
// hub with `WS_TEST_HUB_PAYMENTS`, which a file of this suite gets with
// `test.use({ payments: true })`. See bins/ws-api/examples/test_hub/payments.rs.

import type { Page } from "@playwright/test";
import type { Stack } from "../harness/stack";
import { openApp } from "./app";
import { text } from "./messages";

type Hub = Pick<Stack, "hubUrl">;

/** The controls of the provider, such as `events`, which tells the hub what happened since the last time. */
export const providerOf =
  ({ hubUrl }: Hub) =>
  async (path: string) => {
    const answer = await fetch(`${hubUrl}/test-provider/${path}`, { method: "POST" });
    if (!answer.ok) throw new Error(`${path}: ${await answer.text()}`);
    return answer.status === 204 ? null : answer.json();
  };

/** The provider's pages have no address on this machine, so the way there leads to the hub. */
export const leadToProvider = ({ hubUrl }: Hub, page: Page) =>
  page.context().route(/^https:\/\/(checkout|connect)\.example\.com\//, (route) => {
    const { hostname, pathname } = new URL(route.request().url());
    const location = `${hubUrl}/test-provider/${hostname.split(".")[0]}${pathname}`;
    return route.fulfill({ status: 302, headers: { location } });
  });

/**
 * Sets up the person on the page, or the organisation they own, up to the
 * provider's word that all is answered, which the hub has yet to hear.
 */
export async function answerProvider(page: Page, organisation?: string): Promise<void> {
  const press = (name: string) => page.getByRole("button", { name, exact: true }).click();
  const isPerson = organisation === undefined;
  await openApp(page, isPerson ? "/receive-money" : `/organisation-money/${organisation}`);
  await press(text("money.receive.chooseCountry"));
  await press("Germany");
  for (const statement of isPerson
    ? (["money.adult", "money.receive.notice"] as const)
    : (["money.organisation.mayAct", "money.organisation.notice"] as const))
    await page.getByRole("checkbox", { name: text(statement) }).click();
  await press(text("money.toProvider"));
  await press("Answer");
}
