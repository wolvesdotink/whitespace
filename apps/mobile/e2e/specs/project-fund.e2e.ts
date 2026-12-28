// What the fund of a project is for and what it was spent on, as its owner
// says it on a hub that takes payments, and an owner of an organisation for the
// project of that. No other spec opens these screens.

import { randomBytes } from "node:crypto";
import { loadCrypto } from "@whitespace/crypto";
import { expect, test } from "../fixtures";
import { isolated, newProfile, openApp, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { answered } from "../support/collaboration";
import { createOrganisation, ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({
  pages: true,
  payments: true,
  hubEnv: { WS_TEST_HUB_VOICES: "yes", WS_TEST_HUB_PROVES_WEBSITES: "yes" },
});

test("an owner says what the fund is for, lists what was paid from it, and takes one entry back", async ({
  page,
  shoot,
}) => {
  test.slow();
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await signedInAccount(page, newProfile("Ada Author"));
  await openApp(page, "/new-project");
  await page.getByTestId("project-name").fill("Night Shift");
  await button(text("newProject.create")).click();
  const missing = page.getByText(text("money.fund.missing"));
  await expect(missing).toBeVisible();
  await page.getByRole("link", { name: text("money.shares.title") }).click();
  const shares = page.getByTestId("shares");
  await expect(shares.getByText(text("money.fund.missing"))).toBeVisible();

  await page.getByTestId("purpose").fill("Paint, brushes and the rent of the studio.");
  await button(text("money.fund.save")).click();
  await expect(shares.getByText(text("money.fund.missing"))).toHaveCount(0);
  await expect(page.locator(":focus")).toContainText(text("money.fund.for"));
  const fund = page.getByTestId("fund");
  await expect(fund).toContainText("Paint, brushes and the rent of the studio.");

  for (const [day, amount, words] of [
    ["2026-05-30", "12.50", "Two brushes, and Supercalifragilisticexpialidociouspaint"],
    ["31.05.2026", "480", "The rent of May"],
  ] as const) {
    await page.getByTestId("spent-on").fill(day);
    await page.getByTestId("spent-amount").fill(amount);
    await page.getByTestId("spent-words").fill(words);
    await button(text("money.fund.add")).click();
    await expect(fund).toContainText(words);
    await expect(page.getByTestId("spent-words")).toHaveValue("");
  }
  // The browser asks before it drops an entry that somebody began.
  await page.getByTestId("spent-words").fill("Tea");
  const asked: string[] = [];
  page.on("dialog", (dialog) => {
    asked.push(dialog.type());
    void dialog.dismiss();
  });
  await page.close({ runBeforeUnload: true });
  await expect.poll(() => asked).toEqual(["beforeunload"]);
  await page.getByTestId("spent-words").fill("");
  await fund.getByRole("button", { name: /The rent of May/ }).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await shoot(page, "the question");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("money.fund.takeBack"), exact: true })
    .click();
  await expect(fund).not.toContainText("The rent of May");
  await expect(fund).toContainText(/480/);

  await expectNoHorizontalOverflow(page, "the fund");
  await shoot(page, "the fund");
  await walkScreen(page, "the fund");
  await expectAccessible(page, "the fund");
  await page.setViewportSize({ width: 195, height: 700 });
  await expectNoHorizontalOverflow(page, "the fund at 195 pixels");
  await shoot(page, "the fund at 195 pixels");

  await page.goBack();
  await expect(page.getByTestId("project-money")).toBeVisible();
  await expect(missing).toHaveCount(0);
});

test("an owner of an organisation divides the money of its project and says what the fund is for", async ({
  page,
  shoot,
  stack,
}) => {
  test.slow();
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await signedInAccount(page, newProfile("Vera Viewer"));
  const { client } = await ownAuthor(page, await loadCrypto(), stack);
  const name = "Harbour Museum";
  const organisation = await createOrganisation(client, {
    name,
    description: "Ships and the people who built them.",
    website: `https://harbour-${randomBytes(4).toString("hex")}.example`,
    legal_notice: { entity: name, address: "1 Quay Road", contact: "mail@harbour.example" },
  });
  await openApp(page, `/organisation/${organisation}`);
  await button(text("voice.setUp")).click();
  await expect(page.getByTestId("voice")).toContainText(
    text("voice.can", { name: isolated(name) }),
  );
  const body = { name: "Night Shift", creation_key: randomBytes(16).toString("hex") };
  await answered(client.post("/projects", { query: { organisation }, body }));

  await openApp(page, `/organisation-projects/${organisation}`);
  const link = page.getByRole("link", {
    name: text("money.shares.titleName", { name: isolated("Night Shift") }),
  });
  await expect(link).toBeVisible();
  // Beside it, the project itself opens in the organisation's name.
  await expect(
    page.getByRole("link", { name: /Night Shift.*, open the project$/ }),
  ).toHaveAttribute("href", new RegExp(`^/project/[0-9a-f]{32}\\?organisation=${organisation}$`));
  await expectNoHorizontalOverflow(page, "the projects of an organisation");
  await shoot(page, "the projects of an organisation");
  await walkScreen(page, "the projects of an organisation");
  await expectAccessible(page, "the projects of an organisation");
  const size = page.viewportSize();
  await page.setViewportSize({ width: 195, height: 700 });
  await expectNoHorizontalOverflow(page, "the projects of an organisation at 195 pixels");
  await shoot(page, "the projects of an organisation at 195 pixels");
  if (size !== null) await page.setViewportSize(size);
  await link.click();

  const shares = page.getByTestId("shares");
  await expect(shares).toContainText(text("money.organisation.you", { name: isolated(name) }));
  await expect(shares).toContainText(text("money.fund.missing"));
  await page.getByTestId(`share-${organisation}`).fill("1");
  await page.getByTestId("share-fund").fill("1");
  await button(text("money.shares.save")).click();
  await expect(page.getByTestId("own-share")).toContainText("50%");
  await page.getByTestId("purpose").fill("Paint and the rent of the studio.");
  await button(text("money.fund.save")).click();
  await expect(shares).not.toContainText(text("money.fund.missing"));
  await expect(page.getByTestId("fund")).toContainText("Paint and the rent of the studio.");
  await button(text("money.shares.accept")).click();
  await page.getByRole("link", { name: text("money.receive.title") }).scrollIntoViewIfNeeded();
  await shoot(page, "the shares of its project");
  await expectAccessible(page, "the shares of its project");
  await page.setViewportSize({ width: 195, height: 700 });
  await expectNoHorizontalOverflow(page, "the shares of its project at 195 pixels");
  await page.getByRole("link", { name: text("money.receive.title") }).click();
  await expect(page).toHaveURL(new RegExp(`/organisation-money/${organisation}$`));
});
