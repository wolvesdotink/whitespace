// The main key of an organisation, with two owners. One of them replaces it by
// means of the website, as somebody with a stolen device and that website
// could. The other is asked, says no, and replaces it again. Somebody who
// follows it is asked in the end as well.

import { randomBytes } from "node:crypto";
import type { Page } from "@playwright/test";
import { loadCrypto } from "@whitespace/crypto";
import { expect, test } from "../fixtures";
import { isolated, newProfile, openApp, secondAccount, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { answered } from "../support/collaboration";
import { createOrganisation, ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({
  pages: true,
  hubHandlers: true,
  hubEnv: { WS_TEST_HUB_VOICES: "yes", WS_TEST_HUB_PROVES_WEBSITES: "yes" },
});

const from = isolated("Studio North");
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

test("an owner is asked about a main key that another one replaced, says no and replaces it again", async ({
  page,
  newContext,
  shoot,
  stack,
}) => {
  test.slow();
  const inspect = async (on: Page, name: string) => {
    const usual = on.viewportSize();
    await on.setViewportSize({ width: 195, height: 390 });
    await expectNoHorizontalOverflow(on, `${name}, narrow`);
    if (usual !== null) await on.setViewportSize(usual);
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const crypto = await loadCrypto();
  await signedInAccount(page, newProfile("Vera Viewer"));
  const other = await secondAccount(newContext, newProfile("Ada Author"));
  const vera = await ownAuthor(page, crypto, stack);
  const ada = await ownAuthor(other.page, crypto, stack);
  const website = `https://north-${randomBytes(4).toString("hex")}.example`;
  const id = await createOrganisation(vera.client, {
    name: "Studio North",
    description: "Ships and the people who built them.",
    website,
    legal_notice: { entity: "Studio North", address: "1 Quay Road", contact: "mail@north.example" },
  });
  const body = { account: ada.session.accountText, role: "owner" } as const;
  const invitations = "/organisations/{id}/invitations";
  const invited = await answered(vera.client.post(invitations, { path: { id }, body }));
  await answered(
    ada.client.post("/organisations/{id}/invitations/{invitation_id}/accept", {
      path: { id, invitation_id: invited.id },
    }),
  );

  await openApp(page, `/organisation/${id}`);
  await button(page, text("voice.setUp")).click();
  await expect(page.getByTestId("voice")).toContainText(text("voice.can", { name: from }));
  const reader = (await secondAccount(newContext, newProfile("Finn Follower"))).page;
  await openApp(reader, `/organisation-page/${id}`);
  await button(reader, text("follow.follow")).click();
  await expect(button(reader, text("follow.unfollow"))).toBeVisible();

  await page.getByRole("link", { name: text("mainKey.title"), exact: true }).click();
  await expect(page.getByTestId("main-key-change")).toBeVisible();
  await inspect(page, "an owner has the main key");

  /** Replaces the main key on `on`, and answers its code. */
  const replace = async (on: Page, name: string) => {
    await button(on, text("organisation.showCode")).click();
    const places = on.getByTestId("website-code");
    await expect(places).toContainText(`${website}/.well-known/whitespace-root-key.txt`);
    await inspect(on, name);
    const code = /(\d{5} ){5}\d{5}/.exec((await places.textContent()) ?? "")?.[0] ?? "";
    await button(on, text("mainKey.replace")).click();
    await expect(on.getByTestId("confirm-question")).toBeFocused();
    await on
      .getByTestId("confirm")
      .getByRole("button", { name: text("mainKey.replace"), exact: true })
      .click();
    await expect(on.getByTestId("main-key-after")).toBeVisible();
    return code;
  };
  await openApp(other.page, `/organisation-key/${id}`);
  const theirs = await replace(other.page, "an owner without the main key");
  await inspect(other.page, "after a replacement");

  // The handler writes the notification after the replacement is through.
  await expect
    .poll(async () => {
      const { notifications } = await answered(vera.client.get("/notifications/mine"));
      return notifications.map(({ about }) => about.kind);
    })
    .toContain("organisation_key_replaced");
  await openApp(page, "/inbox");
  await expect(page.getByText(text("notifications.organisationKeyReplaced"))).toBeVisible();
  await page.getByRole("link", { name: text("mainKey.title"), exact: true }).click();
  const question = page.getByTestId("main-key-question");
  await expect(question).toContainText(theirs);
  await inspect(page, "the question");
  await button(page, text("mainKey.otherCode")).click();
  await expect(question).toContainText(text("mainKey.declined", { from }));
  await inspect(page, "after a no");
  const own = await replace(page, "a replacement after a no");
  expect(own).not.toBe(theirs);
  await expect(question).toHaveCount(0);

  await openApp(other.page, `/organisation/${id}`);
  const asked = other.page.getByTestId("main-key-question");
  await expect(asked).toContainText(own);
  await inspect(other.page, "the question on the page of the organisation");
  await button(other.page, text("mainKey.sameCode")).click();
  await expect(asked).toHaveCount(0);

  // The page of the organisation asks its followers. Until they answer, the feed says so.
  await openApp(reader, `/organisation-page/${id}`);
  const readers = reader.getByTestId("main-key-question");
  await expect(readers).toContainText(own);
  await inspect(reader, "the question to a follower");
  await openApp(reader, "/");
  await expect(reader.getByTestId("main-key-open")).toContainText(from);
  await inspect(reader, "the feed of a follower");
  await reader.getByRole("link", { name: text("mainKey.openPage"), exact: true }).click();
  await button(reader, text("mainKey.sameCode")).click();
  await expect(reader.getByTestId("main-key-part")).toBeFocused();
  const replaced = reader.getByTestId("main-key-replaced");
  await button(reader, text("organisation.showCode")).click();
  await expect(replaced).toContainText(own);
  await expect(readers).toHaveCount(0);
  await inspect(reader, "the page after a yes");
});
