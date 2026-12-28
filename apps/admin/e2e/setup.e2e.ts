// What a staff member does, against the real hub, one test for each part:
// a new device set up and other members enrolled, changed and revoked; a
// reported post decided, its complaints, the staff log, and the device
// forgotten; a reported comment and a reported story; a reported profile;
// the servers and the costs; payment cases; an objection to a paid part; suspensions and closings; an
// organisation's page; reported messages; the collections in Explore. The tests share one hub, and each signs in with a new key. The
// steps are walked with the keyboard and checked by axe in light and dark,
// and at 360 wide.

import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page, Route } from "@playwright/test";
import { systemClock } from "@whitespace/crypto";
import { scene } from "@whitespace/crypto/test-png";
import viewer from "@whitespace/crypto/test-viewer-fixture";
import { createIntl } from "react-intl";
import en from "../../../packages/i18n/messages/admin/en.json";
import { expectAccessible, expectNoHorizontalOverflow } from "../../mobile/e2e/support/checks";
import { walkScreen } from "../../mobile/e2e/support/keyboard";
import { expectAnnounced } from "../../mobile/e2e/support/live";
import { showScheme } from "../../mobile/e2e/support/scheme";
import { stored } from "../../mobile/e2e/support/storage";
import type { Kind } from "../src/moderation/words";
import type { ObjectionCase } from "../src/objections/words";
import type { PaymentActionInput, PaymentView } from "../src/payments/words";
import { type Admin, expect, STORY_WORDS, test } from "./fixtures";
import { heading, link, signInAnother, signInMember } from "./support";

const intl = createIntl({ locale: "en", timeZone: "UTC", messages: en });
/** An English message about content of `kind`, as the case screen says it. */
const of = (kind: Kind, id: keyof typeof en) =>
  intl.formatMessage({ id }, { kind, by: "complaint" });

declare global {
  interface Window {
    wsPolicyViolation(violation: string): void;
    wsRevoked: string[];
  }
}

/** Collects every content security policy violation the page reports, across reloads. */
async function policyViolations(page: Page): Promise<string[]> {
  const found: string[] = [];
  await page.exposeFunction("wsPolicyViolation", (violation: string) => found.push(violation));
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (event) =>
      window.wsPolicyViolation(`${event.effectiveDirective} ${event.blockedURI}`),
    );
  });
  return found;
}

/** Every object address the page revokes, in `window.wsRevoked`. */
async function recordRevoked(page: Page): Promise<void> {
  await page.addInitScript(() => {
    window.wsRevoked = [];
    const revoke = URL.revokeObjectURL.bind(URL);
    URL.revokeObjectURL = (address: string) => {
      window.wsRevoked.push(address);
      revoke(address);
    };
  });
}

/** Every request `page` sends to the origin of `url`, as `METHOD /path`, and whether it was signed. */
function requestsTo(page: Page, url: string): { line: string; signed: boolean }[] {
  const { origin } = new URL(url);
  const seen: { line: string; signed: boolean }[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (url.origin !== origin || request.method() === "OPTIONS") return;
    const signed = request.headers()["whitespace-signature"] !== undefined;
    seen.push({ line: `${request.method()} ${url.pathname}`, signed });
  });
  return seen;
}

/**
 * Tab reaches every control, axe passes in both schemes, and nothing
 * overflows at 360 wide. Answers the labels of the stops, in order.
 */
async function checkStep(
  page: Page,
  step: string,
  shoot: (page: Page, name: string) => Promise<void>,
): Promise<string[]> {
  const stops = await walkScreen(page, step);
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${step} (${scheme})`);
  }
  await showScheme(page, null);
  await shoot(page, step);
  const viewport = page.viewportSize();
  if (viewport === null) throw new Error("The page has no viewport.");
  await page.setViewportSize({ width: 360, height: 780 });
  await expectNoHorizontalOverflow(page, `${step} at 360 wide`);
  await shoot(page, `${step} at 360 wide`);
  await page.setViewportSize(viewport);
  return stops;
}

/** The button `label` of the one open complaint of a case. */
const complaintButton = (page: Page) => (label: string) =>
  page.getByRole("button", { name: `${label} (`, exact: false });

const advertising = (kind: string, marked: boolean) =>
  intl.formatMessage({ id: "case.advertising" }, { kind, marked: `${marked}` });

/** Answers as the hub does for an image or a piece it does not hold. */
async function notHeld(route: Route): Promise<void> {
  // The hub's own headers let the page read the answer.
  const response = await route.fetch();
  const problem = { type: "about:blank", title: "Not Found", status: 404, code: "image_not_found" };
  const contentType = "application/problem+json";
  await route.fulfill({ response, status: 404, contentType, body: JSON.stringify(problem) });
}

/** The words of a case's only image, whose description is `alt`. */
const imageWords = (alt: string) => (id: keyof typeof en) =>
  intl.formatMessage({ id }, { position: 1, count: 1, alt });

const notice = {
  // Markup, an address, a right-to-left override and a word longer than any line.
  explanation: `Calls for violence. <b>Bold</b> https://example.org \u202Eesrever ${"x".repeat(1500)}`,
  name: "A. Reporter",
  email: "reporter@example.org",
};

/** What the page does from here on that its policy or the hub's rules forbid, to check at the end. */
async function watch(page: Page, admin: Admin) {
  const violations = await policyViolations(page);
  const sent = requestsTo(page, admin.stack.hubUrl);
  const opsSent = requestsTo(page, admin.opsUrl);
  const unsigned = () => sent.filter((request) => !request.signed).map(({ line }) => line);
  return { violations, sent, opsSent, unsigned };
}

/** Holds the requests to `url` until the function it answers is called, which lets them and later ones through. */
async function hold(page: Page, url: string) {
  let open = () => {};
  const held = new Promise<void>((resolve) => {
    open = resolve;
  });
  await page.route(url, async (route) => {
    await held;
    await route.continue();
  });
  return open;
}

// The app speaks "en", so the time is the US form, to the second, with its zone.
const time =
  "\\w{3} \\d{1,2}, \\d{4}, \\d{1,2}:\\d{2}:\\d{2} [AP]M [A-Z]{2,5}(?:[+-]\\d{1,2}(?::\\d{2})?)?";

/** Opens the staff log, whose newest entries say `sentences`, under the hub's head hash. Answers that hash. */
async function expectLogged(page: Page, admin: Admin, sentences: string[]) {
  const hubLog = await admin.owner.log();
  if (!hubLog.ok) throw new Error(hubLog.error.message);
  await link(page, en["log.title"]).click();
  await expect(heading(page, en["log.title"])).toBeVisible();
  await expect(page.getByTestId("head")).toHaveText(hubLog.data.head ?? "");
  const entries = page.getByTestId("entries").getByRole("listitem");
  const seqs = hubLog.data.entries.map(({ seq }) => seq);
  for (const [index, sentence] of sentences.entries()) {
    await expect(entries.nth(index)).toHaveText(
      new RegExp(`^No\\. ${seqs[index]}, ${time}${sentence.replaceAll(".", "\\.")}$`),
    );
  }
  return hubLog.data.head;
}

test("a staff member sets up a device, sees what the role allows, and as an owner enrols, changes and revokes another", async ({
  page,
  admin,
  shoot,
  newContext,
}) => {
  const { violations, sent, opsSent, unsigned } = await watch(page, admin);
  const infraLink = link(page, en["infra.title"]);
  const staffLink = link(page, en["staff.title"]);

  await page.goto("/");
  await expect(heading(page, en["key.title"])).toBeVisible();
  await checkStep(page, "no key", shoot);
  await page.getByRole("link", { name: en["free_software.title"] }).click();
  await expect(page.getByRole("link", { name: en["free_software.source"] })).toBeVisible();
  await page.getByRole("link", { name: en["free_software.back"] }).click();
  await page.getByRole("button", { name: en["key.make"] }).click();
  await expectAnnounced(page, "announcement", en["key.made"]);

  await expect(heading(page, en["staff_id.title"])).toBeVisible();
  const publicKey = (await page.getByTestId("public-key").textContent()) ?? "";
  await checkStep(page, "staff id", shoot);
  const field = page.getByRole("textbox", { name: en["staff_id.label"] });
  const signIn = page.getByRole("button", { name: en["staff_id.submit"] });
  // A value that is no staff id never reaches the hub.
  await field.fill("not a staff id");
  await signIn.click();
  await expect(page.getByText(en["staff_id.invalid"])).toBeVisible();
  expect(sent).toEqual([]);
  // A staff id the hub does not know with this key.
  await field.fill("0123456789abcdef0123456789abcdef");
  await signIn.click();
  await expect(page.getByText(en["refusal.not_staff"])).toBeVisible();

  const enrolled = await admin.owner.enrol(publicKey, ["moderator"]);
  if (!enrolled.ok) throw new Error(enrolled.error.message);
  const staffId = enrolled.data.staff;
  await field.fill(staffId);
  await signIn.click();
  await expect(heading(page, en["home.title"])).toBeVisible();
  await expectAnnounced(page, "announcement", en["signed_in"]);
  await expect(page.getByTestId("roles")).toHaveText("Your roles: Moderator");
  await expect(staffLink).toHaveCount(0);
  await expect(infraLink).toHaveCount(0);
  await checkStep(page, "moderator", shoot);

  // Opened by hand, the section says the role does not include it, and asks the hub for nothing but who this is.
  const beforeStaff = sent.length;
  await page.goto("/staff");
  await expect(page.getByText(en["staff.not_in_role"])).toBeVisible();
  expect(sent.slice(beforeStaff).map(({ line }) => line)).toEqual(["GET /staff/me"]);
  await page.goto("/infrastructure");
  await expect(page.getByText(en["infra.not_in_role"])).toBeVisible();
  expect(opsSent).toEqual([]);

  const promoted = await admin.owner.setRoles(staffId, ["owner", "moderator"]);
  if (!promoted.ok) throw new Error(promoted.error.message);
  await page.goto("/");
  await expect(page.getByTestId("roles")).toHaveText("Your roles: Owner and Moderator");
  await page.getByRole("link", { name: en["free_software.title"] }).click();
  await expect(page.getByRole("link", { name: en["free_software.source"] })).toBeVisible();
  await expect(page.getByRole("link", { name: en["free_software.back"] })).toHaveCount(0);
  await staffLink.click();
  await expect(heading(page, en["staff.title"])).toBeVisible();
  const members = page.getByTestId("member");
  await expect(members).toHaveText([
    `${admin.ownerId}: Owner`,
    `${staffId} (you): Owner and Moderator`,
  ]);
  await expect(page.getByTestId("key").filter({ hasText: ", this device" })).toHaveCount(1);
  await checkStep(page, "staff list", shoot);

  // The owner enrols a second person, who makes a key in a browser profile of their own.
  const newcomer = await (await newContext()).newPage();
  await newcomer.goto("/");
  await newcomer.getByRole("button", { name: en["key.make"] }).click();
  await expect(heading(newcomer, en["staff_id.title"])).toBeVisible();
  const newKey = (await newcomer.getByTestId("public-key").textContent()) ?? "";
  const keyField = page.getByRole("textbox", { name: en["enrol.key"] });
  const enrol = page.getByRole("button", { name: en["enrol.submit"] });
  // A text that is no staff key, and no role, never reach the hub.
  await keyField.fill("not a key");
  await enrol.click();
  await expect(page.getByText(en["enrol.error.key"])).toBeVisible();
  await expect(page.getByText(en["enrol.error.roles"])).toBeVisible();
  expect(sent.map(({ line }) => line)).not.toContain("POST /staff/members");
  await keyField.fill(newKey);
  await page.getByRole("checkbox", { name: en["role.moderator"] }).click();
  const enrolStops = await checkStep(page, "enrol form", shoot);
  const firstField = enrolStops.indexOf(`textbox "${en["enrol.key"]}"`);
  expect([...enrolStops.slice(firstField), ...enrolStops.slice(0, firstField)].slice(0, 8)).toEqual(
    [
      `textbox "${en["enrol.key"]}"`,
      ...(
        [
          "role.owner",
          "role.moderator",
          "role.operator",
          "role.finance",
          "role.auditor",
          "role.curator",
        ] as const
      ).map((id) => `checkbox "${en[id]}"`),
      `button "${en["enrol.submit"]}"`,
    ],
  );
  await enrol.click();
  const enrolQuestion = page.getByText(en["enrol.question"].replace("{roles}", "Moderator"), {
    exact: false,
  });
  await expect(enrolQuestion.locator("..")).toBeFocused();
  await expect(enrolQuestion).toContainText(en["role_does.moderator"]);
  await page.getByRole("button", { name: en["enrol.cancel"] }).click();
  await expect(enrol).toBeFocused();
  await enrol.click();
  await checkStep(page, "enrol question", shoot);
  // The hub's answer is held until the busy state shows.
  let releaseEnrol = () => {};
  const enrolHeld = new Promise<void>((resolve) => {
    releaseEnrol = resolve;
  });
  await page.route("**/staff/members", async (route) => {
    if (route.request().method() === "POST") await enrolHeld;
    await route.continue();
  });
  await page.getByRole("button", { name: en["enrol.confirm"] }).click();
  await expect(page.getByRole("button", { name: en["enrol.sending"] })).toBeDisabled();
  releaseEnrol();
  await expectAnnounced(page, "announcement", en["enrol.done"]);
  await page.unroute("**/staff/members");
  await expect(
    page.getByRole("heading", { name: en["enrol.result"], level: 2 }).locator(".."),
  ).toBeFocused();
  const newId = (await page.getByTestId("enrolled-staff").textContent()) ?? "";
  expect(newId).toMatch(/^[0-9a-f]{32}$/);
  await expect(members).toHaveText([
    `${admin.ownerId}: Owner`,
    `${staffId} (you): Owner and Moderator`,
    `${newId}: Moderator`,
  ]);
  await expect(keyField).toHaveValue("");
  await expect(page.getByRole("checkbox", { name: en["role.moderator"] })).not.toBeChecked();
  const enrolLog = await admin.owner.log();
  if (!enrolLog.ok) throw new Error(enrolLog.error.message);
  expect(enrolLog.data.entries[0]).toMatchObject({
    action: "enrol_member",
    actor: staffId,
    resource: newId,
  });
  const afterEnrol = await stored(page);
  expect([afterEnrol.keys, afterEnrol.entries, afterEnrol.cached]).toEqual([
    ["whitespace-admin/device/key", "whitespace-admin/device/staff"],
    [],
    [],
  ]);
  expect(page.url()).toBe(`${admin.stack.url}/staff`);
  // The new member signs in with the staff id and sees what a moderator sees.
  await newcomer.getByRole("textbox", { name: en["staff_id.label"] }).fill(newId);
  await newcomer.getByRole("button", { name: en["staff_id.submit"] }).click();
  await expect(heading(newcomer, en["home.title"])).toBeVisible();
  const newcomerNav = newcomer.getByRole("navigation");
  await expect(newcomerNav.getByRole("link", { name: en["moderation.title"] })).toBeVisible();
  await expect(newcomerNav.getByRole("link", { name: en["staff.title"] })).toHaveCount(0);

  // The owner gives the new member the auditor role as well.
  const newRow = page.getByTestId("members").getByRole("listitem").filter({ hasText: newId });
  await page.getByRole("button", { name: `Change roles of ${newId}` }).click();
  const newRoles = page.getByRole("group", { name: `Roles of ${newId}` });
  await expect(newRoles.getByRole("checkbox", { name: en["role.moderator"] })).toBeChecked();
  await newRoles.getByRole("checkbox", { name: en["role.auditor"] }).click();
  await checkStep(page, "change roles", shoot);
  const save = page.getByRole("button", { name: en["change.save"] });
  await save.click();
  const rolesQuestion = page.getByText(`Change the roles of ${newId}?`, { exact: false });
  await expect(rolesQuestion.locator("..")).toBeFocused();
  await expect(rolesQuestion).toContainText(
    `They gain Auditor. Auditor: ${en["role_does.auditor"]}`,
  );
  await page.getByRole("button", { name: en["change.cancel"] }).click();
  await expect(save).toBeFocused();
  await save.click();
  // The members are read again before the question shows.
  await expect(rolesQuestion.locator("..")).toBeFocused();
  await checkStep(page, "roles question", shoot);
  await page.getByRole("button", { name: en["change.confirm_roles"] }).click();
  await expectAnnounced(page, "announcement", en["change.roles_set"]);
  await expect(members.nth(2)).toHaveText(`${newId}: Moderator and Auditor`);
  await expect(newRow).toBeFocused();
  // The enrolment's result does not take the change for a key enrolled before.
  await expect(
    page.getByText(en["enrol.roles_differ"].replace("{roles}", "Moderator and Auditor")),
  ).toHaveCount(0);
  // The member's next read shows the new role.
  await newcomer.reload();
  await expect(newcomer.getByTestId("roles")).toHaveText("Your roles: Moderator and Auditor");

  // The owner adds the key of the member's second device, a profile of its own.
  const second = await (await newContext()).newPage();
  await second.goto("/");
  await second.getByRole("button", { name: en["key.make"] }).click();
  await expect(heading(second, en["staff_id.title"])).toBeVisible();
  const secondKey = (await second.getByTestId("public-key").textContent()) ?? "";
  const newKeys = newRow.getByTestId("key");
  await expect(newKeys).toHaveCount(1);
  await page.getByRole("button", { name: `Add a key to ${newId}` }).click();
  const addField = page.getByRole("textbox", { name: `Public key of the new device of ${newId}` });
  await expect(addField).toBeVisible();
  const addSubmit = page.getByRole("button", { name: en["keys.submit"] });
  await addField.fill("not a key");
  await addSubmit.click();
  await expect(newRow.getByText(en["enrol.error.key"])).toBeVisible();
  await addField.fill(secondKey);
  await checkStep(page, "add key", shoot);
  await addSubmit.click();
  const addQuestion = page.getByText(`Add this key to ${newId}?`, { exact: false });
  await expect(addQuestion.locator("..")).toBeFocused();
  await expect(addQuestion).toContainText("They hold Moderator and Auditor.");
  await checkStep(page, "add key question", shoot);
  await page.getByRole("button", { name: en["keys.confirm_add"] }).click();
  await expectAnnounced(page, "announcement", en["keys.added"]);
  await expect(newKeys).toHaveCount(2);
  await expect(newRow).toBeFocused();
  await checkStep(page, "staff list with keys", shoot);
  // The second device signs in with the member's staff id.
  await second.getByRole("textbox", { name: en["staff_id.label"] }).fill(newId);
  await second.getByRole("button", { name: en["staff_id.submit"] }).click();
  await expect(heading(second, en["home.title"])).toBeVisible();
  const secondShort = /[0-9a-f]{8}/.exec(
    (await second.getByTestId("own-key").textContent()) ?? "",
  )?.[0];
  if (secondShort === undefined) throw new Error("The second device shows no key.");

  // The owner revokes that key; the hub's answer is held until the busy state shows.
  const keyOf = `Revoke key ${secondShort}, added [^?]+, of ${newId}`;
  const revokeKey = page.getByRole("button", { name: new RegExp(`^${keyOf}$`) });
  await revokeKey.click();
  const revokeKeyQuestion = page.getByText(new RegExp(`^${keyOf}\\?`));
  await expect(revokeKeyQuestion.locator("..")).toBeFocused();
  await expect(revokeKeyQuestion).toHaveText(
    new RegExp(`^${keyOf}\\? ${en["keys.revoke_facts"].replaceAll(".", "\\.")}$`),
  );
  await page.getByRole("button", { name: en["change.cancel"] }).click();
  await expect(revokeKey).toBeFocused();
  await revokeKey.click();
  await expect(revokeKeyQuestion.locator("..")).toBeFocused();
  await checkStep(page, "revoke key question", shoot);
  let releaseKey = () => {};
  const keyHeld = new Promise<void>((resolve) => {
    releaseKey = resolve;
  });
  await page.route("**/staff/keys/*", async (route) => {
    await keyHeld;
    await route.continue();
  });
  await page.getByRole("button", { name: en["keys.confirm_revoke"] }).click();
  await expect(page.getByRole("button", { name: en["keys.revoking"] })).toBeDisabled();
  releaseKey();
  await expectAnnounced(page, "announcement", en["keys.revoked"]);
  await page.unroute("**/staff/keys/*");
  await expect(newKeys).toHaveCount(1);
  await expect(newKeys).not.toContainText(secondShort);
  await expect(newRow).toBeFocused();
  // The second device's next request is refused, and its app says so.
  await second.reload();
  await expect(heading(second, en["staff_id.title"])).toBeVisible();
  await expect(second.getByText(en["refusal.not_staff"])).toBeVisible();
  await second.context().close();

  // The owner revokes the new member; the hub's answer is held until the busy state shows.
  const revoke = page.getByRole("button", { name: `Revoke ${newId}` });
  await revoke.click();
  const revokeQuestion = page.getByText(`Revoke ${newId}?`, { exact: false });
  await expect(revokeQuestion.locator("..")).toBeFocused();
  await expect(revokeQuestion).toContainText(en["change.revoke_facts"]);
  await page.getByRole("button", { name: en["change.cancel"] }).click();
  await expect(revoke).toBeFocused();
  await revoke.click();
  await checkStep(page, "revoke question", shoot);
  let releaseRevoke = () => {};
  const revokeHeld = new Promise<void>((resolve) => {
    releaseRevoke = resolve;
  });
  await page.route(`**/staff/members/${newId}`, async (route) => {
    await revokeHeld;
    await route.continue();
  });
  await page.getByRole("button", { name: en["change.confirm_revoke"] }).click();
  await expect(page.getByRole("button", { name: en["change.revoking"] })).toBeDisabled();
  releaseRevoke();
  await expectAnnounced(page, "announcement", en["change.revoked"]);
  await page.unroute(`**/staff/members/${newId}`);
  await expect(members.nth(2)).toHaveText(`${newId}: Moderator and Auditor, revoked`);
  await expect(newRow).toBeFocused();
  await expect(newRow.getByRole("button")).toHaveCount(0);
  // The member's next request is refused, and their app says so.
  await newcomer.reload();
  await expect(heading(newcomer, en["staff_id.title"])).toBeVisible();
  await expect(newcomer.getByText(en["refusal.not_staff"])).toBeVisible();
  await newcomer.context().close();
  const changeLog = await admin.owner.log();
  if (!changeLog.ok) throw new Error(changeLog.error.message);
  const secondKeyId = changeLog.data.entries[1]?.resource ?? "";
  expect(secondKeyId.startsWith(secondShort)).toBe(true);
  expect(
    changeLog.data.entries
      .slice(0, 4)
      .map(({ action, actor, resource }) => ({ action, actor, resource })),
  ).toEqual(
    (
      [
        ["revoke_member", newId],
        ["revoke_key", secondKeyId],
        ["add_key", secondKeyId],
        ["set_roles", newId],
      ] as const
    ).map(([action, resource]) => ({ action, actor: staffId, resource })),
  );

  await expectLogged(page, admin, [
    `Member ${staffId} revoked member ${newId}.`,
    `Member ${staffId} revoked key ${secondKeyId}.`,
    `Member ${staffId} added key ${secondKeyId}.`,
  ]);
  expect(unsigned()).toEqual([]);
  expect(opsSent).toEqual([]);
  expect(violations).toEqual([]);
});

test("a member decides a reported post and the complaints about it, reads the log, and leaves nothing on the device", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, sent, opsSent, unsigned } = await watch(page, admin);
  await recordRevoked(page);
  const staffId = await signInMember(page, admin, ["owner", "moderator"]);

  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);

  // A post reported as illegal opens a case, which the member reads from the queue.
  const alt = "Green hills under a pale sun.";
  const { caseId, author, postId, complain } = await admin.report("A post to report.", notice, [
    { bytes: scene(800, 1000, 0), width: 800, height: 1000, altText: alt },
  ]);
  const postState = (state: string) => intl.formatMessage({ id: "case.post_state" }, { state });
  await link(page, en["moderation.title"]).click();
  await expect(heading(page, en["moderation.title"])).toBeVisible();
  await expect(page.getByText(en["moderation.logged"])).toBeVisible();
  const row = page.getByTestId(`case-${caseId}`);
  await expect(page.getByTestId("cases").getByRole("link").first()).toHaveAttribute(
    "data-testid",
    `case-${caseId}`,
  );
  await expect(row).toHaveAccessibleName(
    /^Post\. Opened .+\. 1 report, which says illegal\. Reported as: other\.$/,
  );
  await checkStep(page, "moderation queue", shoot);
  const rootKeyRead = page.waitForRequest((request) =>
    new URL(request.url()).pathname.endsWith("/root-key"),
  );
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(heading(page, en["case.title"])).toBeVisible();
  expect(new URL(page.url()).pathname).toBe(`/moderation/${caseId}`);
  await page.getByRole("button", { name: en["case.copy"] }).click();
  await expectAnnounced(page, "announcement", en["case.copied"]);
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(caseId);
  await expect(page.getByText(notice.name, { exact: true })).toBeVisible();
  await expect(page.getByText(notice.email, { exact: true })).toBeVisible();
  await expect(page.getByText("<b>Bold</b> https://example.org [U+202E]esrever")).toBeVisible();
  await expect(page.getByRole("link", { name: /example\.org/ })).toHaveCount(0);
  await expect(page.getByText(`Author's account: ${author}`)).toBeVisible();
  await expect(page.getByTestId("post-text")).toHaveText("A post to report.");
  await expect(page.getByText(advertising("post", false))).toBeVisible();
  // The read whose address names the author bypasses the browser's HTTP
  // cache, which would keep it for hours: a fetch that stores nothing
  // sends this header.
  expect((await (await rootKeyRead).allHeaders())["cache-control"]).toBe("no-cache");
  // The photo stays covered, and nothing of it is fetched, until the press.
  const words = imageWords(alt);
  const covered = page.getByRole("img", { name: words("case.image_label_covered"), exact: true });
  await expect(covered).toBeVisible();
  await expect(page.getByText(alt, { exact: true })).toBeVisible();
  await expect(page.getByTestId("unseen")).toContainText("You have not seen 1 image");
  expect(sent.some(({ line }) => /\/v1\/objects\/|\/directory\/providers\//.test(line))).toBe(
    false,
  );
  await checkStep(page, "moderation case", shoot);
  expect(await page.title()).toBe("Case · Whitespace admin");
  // The provider's answer is held until the frame says it is loading.
  let releaseObject = () => {};
  const objectHeld = new Promise<void>((resolve) => {
    releaseObject = resolve;
  });
  await page.route("**/moderation/cases/*/images/*", async (route) => {
    await objectHeld;
    await route.continue();
  });
  await page.getByRole("button", { name: words("case.image_show") }).click();
  await expect(page.getByText(words("case.image_loading"))).toBeVisible();
  releaseObject();
  const shown = page.getByRole("img", { name: words("case.image_label_alt"), exact: true });
  await expect(shown).toBeVisible();
  const address = await shown.evaluate(async (element) => {
    const img = element.querySelector("img");
    await img?.decode();
    return img !== null && img.naturalWidth > 0 ? img.src : "";
  });
  expect(address).toMatch(/^blob:/);
  const coverButton = page.getByRole("button", { name: words("case.image_cover") });
  await expect(coverButton).toBeFocused();
  await expect(page.getByTestId("unseen")).toHaveCount(0);
  await checkStep(page, "moderation case, image shown", shoot);
  await coverButton.click();
  await expect(covered).toBeVisible();
  await expect(page.getByRole("button", { name: words("case.image_show") })).toBeFocused();
  expect(await page.evaluate(() => window.wsRevoked)).toContain(address);
  // The photo of an author who keeps it on a computer of theirs is not at the hub: the page
  // shows the hub's preview and says what it is, or why there is none.
  await page.unroute("**/moderation/cases/*/images/*");
  await page.route("**/moderation/cases/*/images/*", notHeld);
  const show = page.getByRole("button", { name: words("case.image_show") });
  await show.click();
  await expect(page.getByText(en["case.image_no_preview"])).toBeVisible();
  await coverButton.click();
  await page.route("**/moderation/cases/*/previews/*", async (route) => {
    const response = await route.fetch();
    const body = Buffer.from("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==", "base64");
    const contentType = "application/octet-stream";
    await route.fulfill({ response, status: 200, contentType, body });
  });
  await show.click();
  await expect(page.getByText(en["case.image_preview"])).toBeVisible();
  await expect(shown).toBeVisible();
  await page.getByRole("link", { name: en["case.back"] }).click();
  await expect(heading(page, en["moderation.title"])).toBeVisible();
  await expect(row).toBeFocused();
  // The read of the photo shares the entry of the opening, unless a minute passed.
  const log = await admin.owner.log();
  if (!log.ok) throw new Error(log.error.message);
  const caseReads = log.data.entries.filter(({ action }) => action === "case_read");
  expect(caseReads[0]).toMatchObject({ actor: staffId, resource: caseId });
  expect(new Set(caseReads.map(({ resource }) => resource))).toEqual(new Set([caseId]));
  const kept = await stored(page);
  expect([kept.keys, kept.entries, kept.cached]).toEqual([
    ["whitespace-admin/device/key", "whitespace-admin/device/staff"],
    [],
    [],
  ]);

  // The member decides the case: a removal against the law that delists the media.
  await row.click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  // The post loads above the form and moves it: a press before that can miss.
  await expect(page.getByTestId("post-text")).toHaveText("A post to report.");
  await expect(covered).toBeVisible();
  const law = "Section 130 of the Criminal Code";
  const explanation = "The post calls for violence against a group.";
  // No action offers to call the report unfounded, as a first one of its
  // reporter without a warning. The removal below leaves that behind.
  await page.getByRole("button", { name: en["decide.outcome_no_action"] }).click();
  const unfounded = page.getByRole("button", { name: /^Unfounded \(Report of .+\)$/ });
  await unfounded.click();
  await expect(page.getByText(/^In the last 184 days no other report /)).toBeVisible();
  const reportStops = await checkStep(page, "unfounded report", shoot);
  expect(
    reportStops
      .map((stop) => stop.replace(/ \(Report of .+\)/, ""))
      .filter((stop) => /nfounded/.test(stop))
      .sort(),
  ).toEqual([
    `button "${en["decide.unfounded_none"]}"`,
    `button "${en["decide.unfounded_counted"]}"`,
  ]);
  await page.getByRole("button", { name: of("post", "decide.outcome_removed") }).click();
  await page.getByRole("button", { name: en["decide.ground_illegal"] }).click();
  await page.getByRole("textbox", { name: of("post", "decide.law") }).fill(law);
  await page.getByRole("checkbox", { name: of("post", "decide.delist") }).click();
  await expect(page.getByText(of("post", "decide.delist_facts"))).toBeVisible();
  await page.getByRole("textbox", { name: of("post", "decide.explanation") }).fill(explanation);
  const stops = await checkStep(page, "decision form", shoot);
  // The walk starts where focus was: its stops in a ring, from the first control of the form.
  const first = stops.indexOf(`button "${en["decide.outcome_no_action"]}"`);
  expect([...stops.slice(first), ...stops.slice(0, first)].slice(0, 12)).toEqual([
    `button "${en["decide.outcome_no_action"]}"`,
    `button "${of("post", "decide.outcome_removed")}"`,
    `button "${en["decide.outcome_marked_as_ad"]}"`,
    `button "${en["decide.ground_illegal"]}"`,
    `button "${en["decide.ground_guideline"]}"`,
    `textbox "${of("post", "decide.law")}"`,
    `checkbox "${en["decide.terrorist"]}"`,
    `checkbox "${of("post", "decide.delist")}"`,
    `checkbox "${of("post", "decide.close")}"`,
    `textbox "${of("post", "decide.explanation")}"`,
    `button "${en["decide.submit"]}"`,
    `button "${en["forget.ask"]}"`,
  ]);
  const decide = page.getByRole("button", { name: en["decide.submit"] });
  await decide.click();
  const question = page.getByText(of("post", "decide.question_delist"), { exact: false });
  await expect(question).toHaveText(
    `${of("post", "decide.question_delist")} ${en["decide.question_once"]}`,
  );
  await expect(question.locator("..")).toBeFocused();
  await page.getByRole("button", { name: en["decide.cancel"] }).click();
  await expect(decide).toBeFocused();
  await decide.click();
  await checkStep(page, "decision question", shoot);
  // The hub's answer is held until the busy state shows.
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(`**/moderation/cases/${caseId}/decision`, async (route) => {
    await held;
    await route.continue();
  });
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expect(page.getByRole("button", { name: en["decide.sending"] })).toBeDisabled();
  release();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(
    page.getByRole("heading", { name: en["case.decision"], level: 2 }).locator(".."),
  ).toBeFocused();
  await expect(page.getByText(of("post", "case.withheld"))).toBeVisible();
  await expect(page.getByText(of("post", "case.delist_media"))).toBeVisible();
  // The post was read before the decision, so the page no longer names its state.
  await expect(page.getByText(/^When this page read it/)).toHaveCount(0);
  await expect(page.getByText(law, { exact: true })).toBeVisible();
  await expect(page.getByRole("heading", { name: en["decide.title"] })).toHaveCount(0);
  await page.getByRole("link", { name: en["case.back"] }).click();
  await expect(heading(page, en["moderation.title"])).toBeVisible();
  await expect(page.getByText(en["moderation.part_empty"])).toBeVisible();
  await page.getByRole("button", { name: en["moderation.reload"] }).click();
  await expect(page.getByText(en["moderation.empty"])).toBeVisible();
  const decidedLog = await admin.owner.log();
  if (!decidedLog.ok) throw new Error(decidedLog.error.message);
  expect(
    decidedLog.data.entries
      .slice(0, 3)
      .map(({ action, actor, resource }) => ({ action, actor, resource })),
  ).toEqual(
    ["media_delist", "case_decide", "case_read"].map((action) => ({
      action,
      actor: staffId,
      resource: caseId,
    })),
  );
  const publicRead = await fetch(`${admin.stack.hubUrl}/posts/${postId}`);
  const answer: unknown = await publicRead.json();
  expect([publicRead.status, answer]).toMatchObject([404, { code: "post_not_found" }]);
  const afterDecision = await stored(page);
  expect([afterDecision.keys, afterDecision.entries, afterDecision.cached]).toEqual([
    ["whitespace-admin/device/key", "whitespace-admin/device/staff"],
    [],
    [],
  ]);
  expect(page.url()).toBe(`${admin.stack.url}/moderation`);

  // No list holds the decided case: its reference, as people quote it, opens
  // it, and one that names no case says so.
  const reference = page.getByRole("textbox", { name: en["moderation.reference"] });
  await reference.fill("0".repeat(32));
  await reference.press("Enter");
  await expect(page.getByText(en["case.not_found"])).toBeVisible();
  await page.getByRole("link", { name: en["case.back"] }).click();
  await reference.fill(caseId.toUpperCase().replace(/.{4}/g, "$& "));
  await page.getByRole("button", { name: en["moderation.find_open"] }).click();
  await expect(page.getByText(of("post", "case.withheld"))).toBeVisible();
  await expect(page.getByText(postState("withheld"))).toBeVisible();
  await page.getByRole("link", { name: en["case.back"] }).click();
  // A reload before the address changed would open the case again.
  await expect(page).toHaveURL(/\/moderation$/);

  // The author complains. The member finds the complaint below the queue, and
  // the case says who decides it in their place.
  const complaintText = `Quoted to criticise it. <i>Read</i> https://example.org \u202Eesrever`;
  const complaintId = await complain(complaintText);
  await page.reload();
  await expect(heading(page, en["moderation.title"])).toBeVisible();
  const complaintLink = page.getByTestId(`complaint-${complaintId}`);
  await expect(complaintLink).toHaveAccessibleName(/^From the post's author\. Received .+\.$/);
  await checkStep(page, "open complaints", shoot);
  await complaintLink.click();
  const leftTo = page.getByText("You made the case's decision, so somebody else decides", {
    exact: false,
  });
  // A test before this one leaves its member on the hub, who can decide too.
  await expect(leftTo).toContainText(admin.ownerId);
  await expect(leftTo).not.toContainText(staffId);
  await expect(page.getByRole("textbox", { name: en["complaint.reasons"] })).toHaveCount(0);

  // Another member reads it in the case and reverses the decision.
  const otherId = await signInAnother(page, admin, ["owner", "moderator"]);
  await complaintLink.click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  // The post loads above the complaint's form and moves it: a press before that can miss.
  // It shows although the hub withholds it, without the photo it delisted.
  await expect(page.getByText(postState("withheld"))).toBeVisible();
  await expect(page.getByTestId("post-text")).toHaveText("A post to report.");
  await expect(page.getByText(en["case.image_delisted"])).toBeVisible();
  await expect(
    page.getByText("Quoted to criticise it. <i>Read</i> https://example.org [U+202E]esrever"),
  ).toBeVisible();
  const ofComplaint = complaintButton(page);
  await ofComplaint(en["complaint.reversed"]).click();
  const reasons = "The post quotes the call in order to criticise it.";
  await page.getByRole("textbox", { name: en["complaint.reasons"] }).fill(reasons);
  const complaintStops = await checkStep(page, "complaint form", shoot);
  const firstStop = complaintStops.indexOf(
    complaintStops.find((stop) => stop.startsWith(`button "${en["complaint.upheld"]} (`)) ?? "",
  );
  // The walk starts where focus was: its stops in a ring, from the complaint's first control.
  expect(
    [...complaintStops.slice(firstStop), ...complaintStops.slice(0, firstStop)]
      .slice(0, 4)
      .map((stop) => stop.replace(/ \(the post's author, received [^)]+\)/, "")),
  ).toEqual([
    `button "${en["complaint.upheld"]}"`,
    `button "${en["complaint.reversed"]}"`,
    `textbox "${en["complaint.reasons"]}"`,
    `button "${en["decide.submit"]}"`,
  ]);
  const decideComplaint = ofComplaint(en["decide.submit"]);
  await decideComplaint.click();
  const complaintQuestion = page.getByText(of("post", "complaint.question_reversed"), {
    exact: false,
  });
  await expect(complaintQuestion).toHaveText(
    [of("post", "complaint.question_reversed"), en["complaint.question_once"]].join(" "),
  );
  await expect(complaintQuestion.locator("..")).toBeFocused();
  await ofComplaint(en["decide.cancel"]).click();
  await expect(decideComplaint).toBeFocused();
  await decideComplaint.click();
  await checkStep(page, "complaint question", shoot);
  let releaseComplaint = () => {};
  const complaintHeld = new Promise<void>((resolve) => {
    releaseComplaint = resolve;
  });
  await page.route(`**/moderation/complaints/${complaintId}/decision`, async (route) => {
    await complaintHeld;
    await route.continue();
  });
  await ofComplaint(en["complaint.confirm"]).click();
  await expect(ofComplaint(en["decide.sending"])).toBeDisabled();
  releaseComplaint();
  await expectAnnounced(page, "announcement", en["complaint.done"]);
  await expect(
    page.getByRole("heading", { name: /^From the post's author\./, level: 3 }).locator(".."),
  ).toBeFocused();
  await expect(page.getByText("Reversed: the case's decision no longer applies.")).toBeVisible();
  await expect(page.getByText(reasons, { exact: true })).toBeVisible();
  await expect(page.getByText(of("post", "case.reversed"))).toBeVisible();
  // The screen reads the post again, which the hub serves again, to
  // somebody without a reading pass as its author chose: not at all.
  await expect(page.getByText(postState("published"))).toBeVisible();
  await expect(page.getByTestId("post-text")).toHaveText("A post to report.");
  const servedAgain = await fetch(`${admin.stack.hubUrl}/posts/${postId}`);
  expect(servedAgain.status).toBe(401);
  await page.getByRole("link", { name: en["case.back"] }).click();
  await expect(page.getByText(en["moderation.complaints_empty"])).toBeVisible();

  // The member, an owner now, reads the staff log: the entries of this
  // walk, newest first, and the head hash. Paging is left to the logic's
  // tests: a page boundary takes 100 entries.
  // One entry stands for the case, its post and its photo each time it
  // opens; it opened once more after the log was read above. The post read once more after the reversal has one
  // only if the steps since the case opened took over a minute.
  const opened = `Member ${staffId} opened case ${caseId}.`;
  const openedByOther = `Member ${otherId} opened case ${caseId}.`;
  const newest = await admin.owner.log();
  const late = newest.ok && newest.data.entries[0]?.action === "case_read";
  const head = await expectLogged(page, admin, [
    ...(late ? [openedByOther] : []),
    `Member ${otherId} decided a complaint about case ${caseId}.`,
    openedByOther,
    `Member ${admin.ownerId} enrolled member ${otherId}.`,
    ...[opened, opened],
    `A decision of member ${staffId} delisted the media of case ${caseId}.`,
    `Member ${staffId} decided case ${caseId}.`,
    ...Array<string>(caseReads.length + 1).fill(opened),
  ]);
  const entries = page.getByTestId("entries").getByRole("listitem");
  await expect(entries.last()).toHaveText(
    new RegExp(`^No\\. 1, ${time}The hub enrolled the first owner, ${admin.ownerId}\\.$`),
  );
  await expect(page.getByText(en["log.end"])).toBeVisible();
  await checkStep(page, "staff log", shoot);
  const afterLog = await admin.owner.log();
  if (!afterLog.ok) throw new Error(afterLog.error.message);
  expect(afterLog.data.head).toBe(head);

  // A reporter complains about a decision of no action on a second post,
  // with a photo the member does not open, and the member reverses it with
  // a removal against the guideline, after ticking delisting once.
  const noAction = await admin.report("A second post to report.", notice, [
    { bytes: scene(800, 1000, 1), width: 800, height: 1000, altText: alt },
  ]);
  const keptCase = await admin.owner.readCase(noAction.caseId);
  if (!keptCase.ok) throw new Error(keptCase.error.message);
  const keptPost = await admin.owner.decide(noAction.caseId, {
    outcome: "no_action",
    explanation: "The post breaks no law.",
    unfounded: Object.fromEntries(
      keptCase.data.reports.map(({ report_id }) => [report_id, "counted"] as const),
    ),
  });
  if (!keptPost.ok) throw new Error(keptPost.error.message);
  const reporterComplaint = await noAction.reporterComplains("The post is spam.");
  await link(page, en["moderation.title"]).click();
  await page.getByTestId(`complaint-${reporterComplaint}`).click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  // The post loads above the complaint's form and moves it: a press before that can miss.
  await expect(page.getByTestId("post-text")).toHaveText("A second post to report.");
  await expect(page.getByText(en["complaint.unfounded"])).toBeVisible();
  await expect(ofComplaint(en["complaint.unfounded_lifted"])).toBeVisible();
  await ofComplaint(en["complaint.reversed"]).click();
  await ofComplaint(en["decide.ground_illegal"]).click();
  await page.getByRole("checkbox", { name: of("post", "decide.delist") }).click();
  await expect(page.getByTestId("unseen")).toContainText("You have not seen 1 image");
  await ofComplaint(en["decide.ground_guideline"]).click();
  await ofComplaint(en["category.spam"]).click();
  const forAuthor = "The post repeats the same advertisement.";
  await page.getByRole("textbox", { name: of("post", "decide.explanation") }).fill(forAuthor);
  await page.getByRole("textbox", { name: en["complaint.reasons"] }).fill("You were right.");
  await checkStep(page, "reporter's complaint form", shoot);
  await ofComplaint(en["decide.submit"]).click();
  await expect(page.getByText(en["complaint.question_once"], { exact: false })).toContainText(
    "the post is removed for everyone at once",
  );
  await ofComplaint(en["complaint.confirm"]).click();
  await expectAnnounced(page, "announcement", en["complaint.done"]);
  await expect(page.getByText("Reversed: the case's decision no longer applies.")).toBeVisible();
  await expect(page.getByText(of("post", "case.reversed_no_action"))).toBeVisible();
  // It lifts what the decision said of the report, which the page reads again.
  await expect(page.getByText(/manifestly unfounded\. That was lifted on /)).toBeVisible();
  await expect(page.getByText(en["complaint.unfounded"])).toHaveCount(0);
  // The screen reads the post again, which the hub now withholds.
  await expect(page.getByText(postState("withheld"))).toBeVisible();
  const noActionCase = await admin.owner.readCase(noAction.caseId);
  if (!noActionCase.ok) throw new Error(noActionCase.error.message);
  const removalCase = noActionCase.data.complaints[0]?.decision?.removal_case_id;
  await expect(
    page.getByRole("link", { name: of("post", "complaint.removal_case") }),
  ).toHaveAttribute("href", `/moderation/${removalCase}`);
  const removedRead = await fetch(`${admin.stack.hubUrl}/posts/${noAction.postId}`);
  expect(removedRead.status).toBe(404);

  // A key the hub no longer accepts leads back to the staff id, with the reason.
  const revoked = await admin.owner.revokeMember(otherId);
  if (!revoked.ok) throw new Error(revoked.error.message);
  await page.reload();
  await expect(heading(page, en["staff_id.title"])).toBeVisible();
  await expect(page.getByText(en["refusal.not_staff"])).toBeVisible();

  await page.getByRole("button", { name: en["forget.ask"] }).click();
  await expect(page.getByText(en["forget.question"])).toBeVisible();
  await checkStep(page, "forget question", shoot);
  await page.getByRole("button", { name: en["forget.confirm"] }).click();
  await expect(heading(page, en["key.title"])).toBeVisible();
  await expectAnnounced(page, "announcement", en["forget.done"]);
  const left = await stored(page);
  expect([left.keys, left.entries, left.cached]).toEqual([[], [], []]);

  // The only unsigned requests are the public reads of the key of the
  // reported post's author, with which the page verifies each signed read of
  // the post: each time the case opened, also while the hub withholds the
  // post, and after the reversal; then of the key of the second post's author,
  // when its case opened and after the reversal that removed it. Each read of
  // a case's post is signed, and so is each of its photo and of the preview.
  const postRootKey = `GET /directory/accounts/${author}/root-key`;
  const postRead = `GET /moderation/cases/${caseId}/post`;
  expect(sent.filter(({ line }) => line === postRead)).toEqual(
    Array(6).fill({ line: postRead, signed: true }),
  );
  const media = (kind: string, times: number) => {
    expect(sent.filter(({ line }) => line.includes(`/cases/${caseId}/${kind}/`))).toEqual(
      Array(times).fill({ line: expect.stringMatching(/\/[0-9a-f]{66}$/), signed: true }),
    );
  };
  media("images", 3);
  media("previews", 2);
  expect(unsigned()).toEqual([
    ...Array(6).fill(postRootKey),
    `GET /directory/accounts/${noAction.author}/root-key`,
    `GET /directory/accounts/${noAction.author}/root-key`,
  ]);
  expect(opsSent).toEqual([]);
  expect(violations).toEqual([]);
});

test("a moderator removes a reported comment and a reported story, and gives each back on a complaint", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, sent, opsSent, unsigned } = await watch(page, admin);
  await signInMember(page, admin, ["moderator"]);
  const ofComplaint = complaintButton(page);

  // A comment reported against the guideline opens a case of its own: the
  // queue names it as a comment, and its page shows the comment with its
  // state, then the post it stands under as context. The member removes
  // the comment.
  const reply = "You should be ashamed of this.";
  const commented = await admin.reportComment("A post with a reply.", reply);
  await link(page, en["moderation.title"]).click();
  const commentRow = page.getByTestId(`case-${commented.caseId}`);
  await expect(commentRow).toHaveAccessibleName(
    /^Comment\. Opened .+\. 1 report\. Reported as: harassment\.$/,
  );
  await commentRow.click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  await expect(page.getByText(`Writer's account: ${commented.writer}`)).toBeVisible();
  await expect(page.getByText(reply, { exact: true })).toBeVisible();
  const commentState = (state: string) =>
    intl.formatMessage({ id: "case.comment_state" }, { state });
  await expect(page.getByText(commentState("published"))).toBeVisible();
  // The post loads above the form and moves it: a press before that can miss.
  await expect(page.getByTestId("post-text")).toHaveText("A post with a reply.");
  await expect(page.getByText(`Author's account: ${commented.author}`)).toBeVisible();
  await expect(page.getByRole("heading", { level: 2 })).toHaveText([
    en["danger.title"],
    en["case.reports"],
    en["case.comment"],
    en["case.comment_post"],
    en["decide.title"],
  ]);
  await page.getByRole("button", { name: of("comment", "decide.outcome_removed") }).click();
  await page.getByRole("button", { name: en["decide.ground_illegal"] }).click();
  await expect(page.getByRole("checkbox", { name: of("post", "decide.delist") })).toHaveCount(0);
  await page.getByRole("button", { name: en["decide.ground_guideline"] }).click();
  await page.getByRole("button", { name: en["category.harassment"] }).click();
  await page
    .getByRole("textbox", { name: of("comment", "decide.explanation") })
    .fill("The comment insults the author.");
  await checkStep(page, "comment case", shoot);
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await expect(page.getByText(en["decide.question_once"], { exact: false })).toHaveText(
    `Decide: remove the comment as against the guideline, rule: harassment. ${en["decide.question_once"]}`,
  );
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(page.getByText(of("comment", "case.withheld"))).toBeVisible();
  await expect(page.getByText(commentState("published"))).toHaveCount(0);
  const listed = async () => {
    const answer = await fetch(`${admin.stack.hubUrl}/comments/by-post/${commented.postId}`);
    const body: unknown = await answer.json();
    return body !== null && typeof body === "object" && "comments" in body ? body.comments : null;
  };
  expect(await listed()).toEqual([]);

  // The writer complains. The page shows the withheld comment, which the
  // post's list no longer holds, and another member reverses the removal,
  // which serves it again.
  const writerComplaint = await commented.complain("My comment was criticism, not an insult.");
  await signInAnother(page, admin, ["moderator"]);
  await page.getByTestId(`complaint-${writerComplaint}`).click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  await expect(page.getByText(reply, { exact: true })).toBeVisible();
  await expect(page.getByText(commentState("withheld"))).toBeVisible();
  // The post loads above the complaint's form and moves it: a press before that can miss.
  await expect(page.getByTestId("post-text")).toHaveText("A post with a reply.");
  await ofComplaint(en["complaint.reversed"]).click();
  await page.getByRole("textbox", { name: en["complaint.reasons"] }).fill("You were right.");
  await ofComplaint(en["decide.submit"]).click();
  await expect(page.getByText(en["complaint.question_once"], { exact: false })).toContainText(
    "the comment is back under its post at once",
  );
  await ofComplaint(en["complaint.confirm"]).click();
  await expectAnnounced(page, "announcement", en["complaint.done"]);
  // The screen reads the comment again, which the hub serves again.
  await expect(page.getByText(commentState("published"))).toBeVisible();
  expect(await listed()).toHaveLength(1);

  // A story reported against the guideline: the queue names it as a story,
  // and its case shows its times, its state and its picture, covered until
  // the press. The member removes the story.
  const storyAlt = "A valley in fog.";
  const storied = await admin.reportStory({
    bytes: scene(720, 1280, 2),
    width: 720,
    height: 1280,
    altText: storyAlt,
  });
  await page.getByRole("link", { name: en["case.back"] }).click();
  await page.getByRole("button", { name: en["moderation.reload"] }).click();
  const storyRow = page.getByTestId(`case-${storied.caseId}`);
  await expect(storyRow).toHaveAccessibleName(
    /^Story\. Opened .+\. 1 report\. Reported as: harassment\.$/,
  );
  const beforeStory = sent.length;
  await storyRow.click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  await expect(page.getByText(`Author's account: ${storied.author}`)).toBeVisible();
  const storyState = (state: string) => intl.formatMessage({ id: "case.story_state" }, { state });
  await expect(page.getByText(storyState("live"))).toBeVisible();
  await expect(page.getByText(advertising("story", true))).toBeVisible();
  await expect(page.getByText(/^Published .+\. End: .+\.$/)).toBeVisible();
  await expect(page.getByText(storyAlt, { exact: true })).toBeVisible();
  await expect(page.getByText(STORY_WORDS, { exact: true })).toBeVisible();
  await expect(page.getByText(`Mentions the account: ${storied.reporter}`)).toBeVisible();
  await expect(page.getByTestId("unseen")).toBeVisible();
  await checkStep(page, "story case", shoot);
  const pictureReads = () =>
    sent.slice(beforeStory).filter(({ line, signed }) => signed && line.includes("/images/"));
  expect(pictureReads()).toEqual([]);
  const words = imageWords(storyAlt);
  await page.getByRole("button", { name: words("case.image_show") }).click();
  await expect(page.getByRole("img", { name: words("case.image_label_alt") })).toBeVisible();
  expect(pictureReads()).toHaveLength(1);
  await expect(page.getByTestId("unseen")).toHaveCount(0);
  await page.getByRole("button", { name: of("story", "decide.outcome_removed") }).click();
  await page.getByRole("button", { name: en["decide.ground_guideline"] }).click();
  await page.getByRole("button", { name: en["category.harassment"] }).click();
  await page
    .getByRole("textbox", { name: of("story", "decide.explanation") })
    .fill("It mocks a person.");
  await checkStep(page, "story case, picture shown", shoot);
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(page.getByText(of("story", "case.withheld"))).toBeVisible();
  await expect(page.getByText(storyState("live"))).toHaveCount(0);
  const liveStories = async () => {
    const answer = await fetch(`${admin.stack.hubUrl}/stories/by-account/${storied.author}`);
    const body: unknown = await answer.json();
    return body !== null && typeof body === "object" && "stories" in body ? body.stories : null;
  };
  expect(await liveStories()).toEqual([]);

  // The author complains, and another member, who still reads the withheld
  // story, reverses the removal, which serves the story again.
  const storyComplaint = await storied.complain("It shows no person.");
  await signInAnother(page, admin, ["moderator"]);
  await page.getByTestId(`complaint-${storyComplaint}`).click();
  await expect(heading(page, en["case.title"])).toBeVisible();
  // The story loads above the complaint's form and moves it: a press before that can miss.
  await expect(page.getByText(storyState("withheld"))).toBeVisible();
  await ofComplaint(en["complaint.reversed"]).click();
  await page.getByRole("textbox", { name: en["complaint.reasons"] }).fill("You were right.");
  await checkStep(page, "story complaint", shoot);
  await ofComplaint(en["decide.submit"]).click();
  await ofComplaint(en["complaint.confirm"]).click();
  await expectAnnounced(page, "announcement", en["complaint.done"]);
  await expect(page.getByText(storyState("live"))).toBeVisible();
  expect(await liveStories()).toHaveLength(1);

  // The only unsigned requests are the public reads of the post a reported
  // comment stands under and of the writer's key, at once, so their order
  // varies: when its case opens and when it opens again with the comment
  // withheld, and the writer's key again after the reversal that serves the
  // comment; then of the key of the story's author, each time the page reads
  // the story. Each read of a case's comment and story and of the picture
  // opened once is signed.
  const reads = unsigned();
  const writerRootKey = `GET /directory/accounts/${commented.writer}/root-key`;
  const postUnder = [
    `GET /posts/${commented.postId}`,
    `GET /directory/accounts/${commented.author}/root-key`,
    writerRootKey,
  ];
  const commentReads = [...postUnder, ...postUnder, writerRootKey];
  const storyRootKey = `GET /directory/accounts/${storied.author}/root-key`;
  const storyReads = [storyRootKey, storyRootKey, storyRootKey];
  const storyRead = `GET /moderation/cases/${storied.caseId}/story`;
  const commentRead = `GET /moderation/cases/${commented.caseId}/comment`;
  expect(sent.filter(({ line }) => line === commentRead)).toEqual(
    Array(3).fill({ line: commentRead, signed: true }),
  );
  expect(sent.filter(({ line }) => line === storyRead)).toEqual(
    Array(3).fill({ line: storyRead, signed: true }),
  );
  expect(reads.splice(-storyReads.length)).toEqual(storyReads);
  expect(reads.splice(-commentReads.length).sort()).toEqual(commentReads.sort());
  expect(reads).toEqual([]);
  expect(opsSent).toEqual([]);
  expect(violations).toEqual([]);
  const kept = await stored(page);
  expect([kept.entries, kept.cached]).toEqual([[], []]);
});

test("a moderator shows a reported video, plays it to the end, looks closer, and takes it off the platform", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, sent, unsigned } = await watch(page, admin);
  await signInMember(page, admin, ["moderator"]);
  const altText = "Coloured bars that move.";
  // A JPEG of exactly the video's size.
  const clip = { x: 0, y: 0, width: 320, height: 240 };
  const poster = new Uint8Array(await page.screenshot({ type: "jpeg", clip }));
  const file = new Uint8Array(
    readFileSync(join(__dirname, "../../../crates/ws-video/tests/fixtures/good.mp4")),
  );
  const { caseId, author } = await admin.report("Watch this.", notice, [], {
    file,
    poster,
    altText,
  });
  const words = (id: keyof typeof en, reason = "altered") =>
    intl.formatMessage({ id }, { medium: "video", position: 1, count: 1, reason });
  const button = (id: keyof typeof en) => page.getByRole("button", { name: words(id) });
  const pieces = () => sent.filter(({ line }) => line.includes("/images/"));

  // Its description shows, and nothing of the video is fetched, until the press.
  await page.goto(`/moderation/${caseId}`);
  await expect(page.getByText(altText, { exact: true })).toBeVisible();
  await expect(page.getByText(words("case.recording_covered"))).toBeVisible();
  await expect(
    page.getByRole("img", { name: words("case.recording_picture_covered") }),
  ).toBeVisible();
  await expect(page.getByTestId("unseen")).toContainText("You have not seen one part");
  expect(pieces()).toEqual([]);
  await button("case.recording_show").focus();
  await page.keyboard.press("Enter");
  // The press shows the poster alone. Nothing plays.
  await expect(page.getByTestId("recording-1").locator("img")).toBeVisible();
  expect(pieces()).toHaveLength(1);
  await expect(button("case.recording_cover")).toBeFocused();
  await checkStep(page, "reported video, shown", shoot);

  // A changed byte in a piece, not in a playlist, plays nothing, and the page says so.
  const change = async (route: Route) => {
    const response = await route.fetch();
    const body = await response.body();
    if (!body.toString("latin1").startsWith("#EXTM3U")) body.writeUInt8(body.readUInt8(20) ^ 1, 20);
    await route.fulfill({ response, body });
  };
  const changes: Promise<void>[] = [];
  await page.route("**/moderation/cases/*/images/*", (route) => {
    changes.push(change(route));
  });
  await button("player.start").click();
  await expect(page.getByText(words("player.failed"))).toBeVisible();
  // The player asks for several pieces at once and fails at the first. One
  // still on its way when the route ends could not be answered any more.
  await Promise.all(changes);
  await page.unroute("**/moderation/cases/*/images/*");
  await button("case.recording_cover").click();
  await expect(page.locator("video")).toHaveCount(0);
  await expect(page.getByTestId("unseen")).toContainText("You have not seen one part");

  // Another try does not help against a piece the hub no longer holds, so none is offered.
  await button("case.recording_show").click();
  await expect(page.getByTestId("recording-1").locator("img")).toBeVisible();
  await page.route("**/moderation/cases/*/images/*", notHeld);
  await button("player.start").click();
  await expect(page.getByText(words("player.failed", "missing"))).toBeVisible();
  await expect(button("case.image_retry")).toHaveCount(0);
  await page.unroute("**/moderation/cases/*/images/*");
  await button("case.recording_cover").click();

  // It plays to the end without sound.
  await button("case.recording_show").click();
  await button("player.start").focus();
  await page.keyboard.press("Enter");
  const media = page.locator("video");
  await expect(media).toHaveJSProperty("ended", true);
  await expect(media).toHaveJSProperty("muted", true);
  await expect(page.getByTestId("unseen")).toHaveCount(0);
  const position = () => media.evaluate((video: HTMLVideoElement) => video.currentTime);
  const end = await position();
  await button("player.back").click();
  await button("player.back").click();
  await expect.poll(position).toBeCloseTo(end - 2 / 30, 2);
  await button("player.forward").click();
  await expect.poll(position).toBeCloseTo(end - 1 / 30, 2);
  await button("player.slow").click();
  await expect(media).toHaveJSProperty("playbackRate", 0.5);
  await expect(button("player.normal")).toBeFocused();
  await checkStep(page, "reported video, played", shoot);

  // Every piece came through the case's own route, signed.
  expect(pieces().every(({ signed }) => signed)).toBe(true);

  // The hub may delist a part alone. Of the video, that leaves nothing to
  // show; of its picture, the rest, and the page never asks for the picture.
  const picture = pieces()[0]?.line.split("/images/")[1];
  const delisting = async (piece: unknown[], delisted: unknown[]) => {
    await page.route("**/moderation/cases/*/post", async (route) => {
      const response = await route.fetch();
      const answer = await response.json();
      answer.derivations[0].delisted = piece;
      await route.fulfill({ response, json: { ...answer, delisted } });
    });
    sent.length = 0;
    await page.reload();
  };
  await delisting([picture], []);
  await expect(page.getByText(words("case.recording_delisted"))).toBeVisible();
  await expect(button("case.recording_show")).toHaveCount(0);
  await page.unroute("**/moderation/cases/*/post");
  await delisting([], [picture]);
  await button("case.recording_show").click();
  await expect(page.getByText(words("case.image_delisted"))).toBeVisible();
  await expect(button("player.start").last()).toBeVisible();
  expect(pieces()).toEqual([]);
  await page.unroute("**/moderation/cases/*/post");
  sent.length = 0;
  await page.reload();
  await button("case.recording_show").click();
  await expect(media).toHaveCount(1);

  // A removal that delists takes it off the page as well.
  await page.getByRole("button", { name: of("post", "decide.outcome_removed") }).click();
  await page.getByRole("button", { name: en["decide.ground_illegal"] }).click();
  await page.getByRole("textbox", { name: of("post", "decide.law") }).fill("Section 130");
  await page.getByRole("checkbox", { name: of("post", "decide.delist") }).click();
  await page
    .getByRole("textbox", { name: of("post", "decide.explanation") })
    .fill("The video calls for violence.");
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(page.getByText(words("case.recording_delisted"))).toBeVisible();
  await expect(media).toHaveCount(0);

  expect(unsigned()).toEqual([`GET /directory/accounts/${author}/root-key`]);
  expect(violations).toEqual([]);
});

test("a moderator enters an order of an authority and removes a post by it, and everybody sees who entered it", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, unsigned } = await watch(page, admin);
  const staffId = await signInMember(page, admin, ["moderator"]);
  const { postId, caseId, author } = await admin.report("A post to order away.", notice);
  const words = { handle: `moss${randomBytes(4).toString("hex")}`, display_name: "Moss", bio: "" };
  const profiled = await admin.reportProfile(words);

  await link(page, en["moderation.title"]).click();
  await page.getByRole("link", { name: en["orders.title"] }).click();
  await expect(heading(page, en["orders.title"])).toBeVisible();
  await expect(page.getByText(en["orders.none"])).toBeVisible();
  // An empty form says at each field what is missing, and sends nothing.
  const submit = page.getByRole("button", { name: en["orders.submit"] });
  await submit.click();
  await expect(page.getByText(en["orders.error.links"])).toBeVisible();
  await page.getByRole("button", { name: en["orders.kind_terrorist"] }).click();
  const law = "Article 3 of Regulation (EU) 2021/784";
  // The browser's clock is UTC.
  const typed = (days: number) =>
    new Date((systemClock() + days * 86_400) * 1000).toISOString().slice(0, 16).replace("T", " ");
  for (const [field, text] of [
    ["authority", "Office of the Interior"],
    ["country", "de"],
    ["reference", "AO-17"],
    ["legalBasis", law],
    ["received", typed(-1)],
    ["silentUntil", typed(30)],
    ["links", `https://example.org/post-comments/${postId}\nhttps://example.org/u/${words.handle}`],
    ["territory", "All member states of the Union"],
    ["redress", "An action before the administrative court"],
  ] as const) {
    await page.getByTestId(`order-${field}`).fill(text);
  }
  await checkStep(page, "order form", shoot);
  await submit.click();
  await expect(page.getByRole("alert")).toContainText("against 2 pieces of content?");
  await page.getByRole("button", { name: en["orders.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["orders.done"]);
  await expect(page.getByText(`by staff id ${staffId}.`)).toBeVisible();
  await checkStep(page, "orders entered", shoot);
  // A letter of the authority lets the hub speak earlier.
  await expect(page.getByText(/^Tell nobody of this order before /)).toBeVisible();
  await page.getByRole("button", { name: en["orders.silence_change"] }).click();
  await page.getByTestId("silence-until").fill(typed(10));
  await page.getByRole("button", { name: en["orders.silence_submit"] }).click();
  await expect(page.getByText(en["orders.error.line"])).toBeVisible();
  await page.getByTestId("silence-reference").fill("AO-17b");
  await checkStep(page, "silence of an order", shoot);
  await page.getByRole("button", { name: en["orders.silence_submit"] }).click();
  await page.getByRole("button", { name: en["orders.silence_confirm"] }).click();
  await expectAnnounced(page, "announcement", en["orders.silence_done"]);
  await expect(page.getByText("AO-17b")).toBeVisible();

  // Both reported cases are ordered now. The post's shows the order, and its removal keeps a copy.
  await page.getByRole("link", { name: en["case.back"] }).click();
  await page.getByRole("button", { name: en["moderation.reload"] }).click();
  await expect(page.getByTestId(`case-${profiled.caseId}`)).toHaveAccessibleName(
    /^Order of an authority, to be met by /,
  );
  await page.getByTestId(`case-${caseId}`).click();
  await expect(page.getByTestId("post-text")).toHaveText("A post to order away.");
  await expect(page.getByText(/^To be met by .+ The time ran out /)).toBeVisible();
  // The box about danger is folded where no report speaks of any, and takes the note of what the police were told.
  await expect(page.getByText(en["danger.now"])).toHaveCount(0);
  await page.getByRole("button", { name: en["danger.show"] }).click();
  await expect(page.getByText(en["danger.now"])).toBeVisible();
  await page.getByRole("button", { name: en["danger.note"] }).click();
  await page.getByTestId("danger-authority").fill("Police of Example");
  await page.getByRole("button", { name: en["danger.hide"] }).click();
  await expect(page.getByTestId("danger-authority")).toBeHidden();
  await page.getByRole("button", { name: en["danger.show"] }).click();
  await expect(page.getByTestId("danger-authority")).toHaveValue("Police of Example");
  await page.getByTestId("danger-sent").fill("The link and the words of the post.");
  await checkStep(page, "note for the police", shoot);
  await page.getByRole("button", { name: en["danger.submit"] }).click();
  await page.getByRole("button", { name: en["danger.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["danger.noted"]);
  await expect(page.getByTestId("danger-note")).toBeFocused();
  await expect(page.getByTestId("danger-note")).toContainText("Police of Example");
  await page.getByRole("button", { name: en["danger.hide"] }).click();
  await page.getByRole("button", { name: of("post", "decide.outcome_removed") }).click();
  await expect(page.getByText(en["decide.ordered_removal"])).toBeVisible();
  await expect(page.getByRole("button", { name: en["decide.ground_guideline"] })).toHaveCount(0);
  await expect(page.getByRole("checkbox", { name: en["decide.terrorist"] })).toBeDisabled();
  await expect(page.getByRole("textbox", { name: of("post", "decide.law") })).toHaveValue(law);
  await page
    .getByRole("textbox", { name: of("post", "decide.explanation") })
    .fill("An authority ordered it.");
  await checkStep(page, "ordered case", shoot);
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(page.getByText(en["case.terrorist"])).toBeVisible();
  await expect(page.getByText(/^An authority forbids telling anybody of this /)).toBeVisible();

  // The profile stays as it is, for a reason. Who entered the order cannot say that there was none.
  await page.getByRole("link", { name: en["case.back"] }).click();
  await page.getByTestId(`case-${profiled.caseId}`).click();
  await page.getByRole("button", { name: en["decide.outcome_no_action"] }).click();
  await expect(page.getByText(en["decide.not_followed_second"])).toBeVisible();
  await expect(page.getByRole("button", { name: en["not_followed.not_an_order"] })).toHaveCount(0);
  await page.getByRole("button", { name: en["not_followed.unclear"] }).click();
  await page.getByRole("textbox", { name: en["decide.reason"] }).fill("It names no words.");
  await checkStep(page, "order not followed", shoot);
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(page.getByText(`${en["not_followed.unclear"]}.`)).toBeVisible();

  // With both decided, the page writes the answer, and the moderator says that it is sent.
  await page.getByRole("link", { name: en["case.back"] }).click();
  await page.getByRole("link", { name: en["orders.title"] }).click();
  await page.getByRole("button", { name: en["orders.answer_show"] }).click();
  const answer = page.getByTestId("order-answer");
  await expect(answer).toBeFocused();
  await expect(answer).toContainText(`- post ${postId}: removed on `);
  await expect(answer).toContainText("ANHANG III");
  await checkStep(page, "answer to an authority", shoot);
  await page.getByRole("button", { name: en["orders.answer_sent"] }).click();
  await page.getByRole("button", { name: en["orders.answer_confirm"] }).click();
  await expectAnnounced(page, "announcement", en["orders.answer_done"]);
  await expect(page.getByText(`says staff id ${staffId}.`)).toBeVisible();

  // The authority withdraws the order, and the post is there again.
  await page.getByRole("button", { name: en["orders.end"] }).click();
  await page.getByRole("button", { name: en["orders.end_submit"] }).click();
  await expect(page.getByText(en["orders.end_missing"])).toBeVisible();
  await page.getByRole("button", { name: en["orders.end_withdrawn"] }).click();
  await checkStep(page, "end of an order", shoot);
  await page.getByRole("button", { name: en["orders.end_submit"] }).click();
  await page.getByRole("button", { name: en["orders.end_confirm"] }).click();
  await expectAnnounced(page, "announcement", en["orders.end_done"]);
  await expect(page.getByTestId("order-end")).toBeFocused();
  await expect(page.getByText(/^This order was withdrawn\./)).toBeVisible();

  expect(unsigned()).toEqual([
    `GET /profiles/${words.handle}`,
    `GET /directory/accounts/${author}/root-key`,
  ]);
  expect(violations).toEqual([]);
});

test("an owner enters an order for information, reads the command for the server, and closes it", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, unsigned } = await watch(page, admin);
  const staffId = await signInMember(page, admin, ["owner"]);
  await link(page, en["information.title"]).click();
  await expect(heading(page, en["information.title"])).toBeVisible();
  await expect(page.getByText(en["orders.none"])).toBeVisible();
  // The browser's clock is UTC.
  const typed = (days: number) =>
    new Date((systemClock() + days * 86_400) * 1000).toISOString().slice(0, 16).replace("T", " ");
  for (const [field, text] of [
    ["authority", "Public prosecutor of Example"],
    ["country", "de"],
    ["reference", "StA-17"],
    ["legalBasis", "Section 22 of the TDDDG"],
    ["received", typed(-1)],
    ["silentUntil", typed(30)],
  ] as const) {
    await page.getByTestId(`information-${field}`).fill(text);
  }
  const submit = page.getByRole("button", { name: en["orders.submit"] });
  await submit.click();
  await expect(page.getByText(en["orders.error.text"])).toBeVisible();
  await page.getByTestId("information-redress").fill("A complaint to the court of Example");
  await checkStep(page, "form of an order for information", shoot);
  await submit.click();
  await page.getByRole("button", { name: en["orders.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["information.done"]);
  const order = page.getByTestId("information-order");
  await expect(order).toContainText(
    new RegExp(`--order [0-9a-f]{32} --records NAMES --by ${staffId} `),
  );
  await expect(order).toContainText("Tell nobody of this order before ");
  const written = page.getByTestId("information-answer");
  await expect(written).toHaveCount(0);
  await page.getByRole("button", { name: en["orders.answer_show"] }).click();
  await expect(written).toBeFocused();
  await expect(written).toContainText("We hold nothing that your order names.");
  await checkStep(page, "order for information", shoot);
  // The command runs on the server meanwhile, so the page takes no false answer for sent.
  const list = /\/moderation\/information-orders$/;
  await page.route(list, async (route) => {
    const response = await route.fetch();
    const { orders, ...more } = await response.json();
    const given = [{ account: "0a".repeat(16), sections: ["identity"], given_at: systemClock() }];
    const body = JSON.stringify({ ...more, orders: [{ ...orders[0], given }] });
    await route.fulfill({ response, body });
  });
  const sent = page.getByRole("button", { name: en["orders.answer_sent"] });
  await sent.click();
  await expect(page.getByText(en["information.changed"])).toBeVisible();
  await expect(written).toContainText("We send you what your order names");
  await page.unroute(list);
  await sent.click();
  await expect(written).toContainText("We hold nothing that your order names.");
  await sent.click();
  await page.getByRole("button", { name: en["orders.answer_confirm"] }).click();
  await expectAnnounced(page, "announcement", en["orders.answer_done"]);
  // Nothing went out, so there is nobody to tell, and no day until which to keep it.
  await expect(order).toContainText(`says staff id ${staffId}.`);
  await expect(page.getByRole("button", { name: en["orders.silence_change"] })).toHaveCount(0);
  await expect(page.getByRole("button", { name: en["information.tell"] })).toHaveCount(0);

  expect(unsigned()).toEqual([]);
  expect(violations).toEqual([]);
});

test("a moderator removes the bio of a reported profile, which says other words meanwhile, and gives it back", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, opsSent, unsigned } = await watch(page, admin);
  await signInMember(page, admin, ["moderator"]);
  const ofComplaint = complaintButton(page);

  // A reported profile whose owner changed the bio since: the page shows the
  // reported words apart from the new ones, and the form says at the bio
  // that choosing it hides nothing.
  const reported = {
    handle: `mock${randomBytes(4).toString("hex")}`,
    display_name: "Not Quill",
    bio: `I am Quill. <b>Bold</b> https://example.org ${"x".repeat(200)}`,
  };
  const waiting = await admin.report("An older case.", notice);
  const profiled = await admin.reportProfile(reported);
  await profiled.save({ ...reported, bio: "I like maps." });
  await link(page, en["moderation.title"]).click();
  const profileRow = page.getByTestId(`case-${profiled.caseId}`);
  await expect(profileRow).toHaveAccessibleName(
    /^Profile\. Opened .+\. 1 report\. Reported as: violence or a threat\.$/,
  );
  // The profile is urgent, so it stands before an older case until the
  // member skips it. Another member has it open.
  const rows = page.getByTestId("cases").getByRole("link");
  await expect(rows.first()).toHaveAttribute("data-testid", `case-${profiled.caseId}`);
  await checkStep(page, "queue with an urgent case", shoot);
  const skip = page.getByRole("button", { name: en["moderation.skip_urgent"] });
  await page.route("**/moderation/cases?cursor=*", (route) => route.abort());
  await skip.click();
  await expect(skip.locator("..").getByText(en["refusal.unreachable"])).toBeVisible();
  await page.unroute("**/moderation/cases?cursor=*");
  await skip.click();
  await expectAnnounced(page, "announcement", en["moderation.skipped"]);
  await expect(rows.first()).toHaveAttribute("data-testid", `case-${waiting.caseId}`);
  await expect(profileRow).toHaveCount(0);
  await expect(page.getByTestId("queue-state")).toBeFocused();
  await page.getByRole("button", { name: en["moderation.reload"] }).click();
  await admin.owner.readCase(profiled.caseId);
  await profileRow.click();
  await expect(page.getByText(`Another moderator, staff id ${admin.ownerId}, `)).toBeVisible();
  await expect(heading(page, en["case.title"])).toBeVisible();
  await expect(page.getByText(`Account: ${profiled.account}`)).toBeVisible();
  await expect(page.getByText(reported.bio, { exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: /example\.org/ })).toHaveCount(0);
  await expect(page.getByText(en["case.profile_changed"])).toBeVisible();
  await expect(page.getByText("I like maps.", { exact: true })).toBeVisible();
  const removeProfile = page.getByRole("button", { name: of("profile", "decide.outcome_removed") });
  await removeProfile.click();
  const bioBox = page.getByRole("checkbox", { name: en["case.profile_bio"] });
  // With the box a screen reader says the reported words, and that others stand there now.
  await expect(bioBox).toHaveAccessibleDescription(`${reported.bio} ${en["decide.field_changed"]}`);
  await expect(page.getByText(en["decide.field_changed"])).toHaveCount(1);
  await checkStep(page, "profile case, other words now", shoot);

  // The owner takes the reported words back. The member removes the bio
  // alone: the public read shows the profile without it.
  await profiled.save(reported);
  await page.getByRole("link", { name: en["case.back"] }).click();
  await profileRow.click();
  const profileState = (state: string) =>
    intl.formatMessage({ id: "case.profile_state" }, { state });
  await expect(page.getByText(profileState("shown"))).toBeVisible();
  await expect(page.getByText(en["case.profile_changed"])).toHaveCount(0);
  await removeProfile.click();
  await expect(page.getByText(en["decide.field_changed"])).toHaveCount(0);
  await expect(page.getByRole("checkbox", { checked: false })).toHaveCount(3);
  await page.getByRole("checkbox", { name: en["case.profile_bio"] }).click();
  await page.getByRole("button", { name: en["decide.ground_guideline"] }).click();
  await page.getByRole("button", { name: en["category.harassment"] }).click();
  await page
    .getByRole("textbox", { name: of("profile", "decide.explanation") })
    .fill("It mocks a person.");
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await checkStep(page, "profile removal question", shoot);
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  const bioAlone = { kind: "profile", fields: en["case.profile_bio"], handle: "no", closed: "no" };
  const withheldBio = intl.formatMessage({ id: "case.withheld" }, bioAlone);
  await expect(page.getByText(withheldBio)).toBeVisible();
  await expect(page.getByText(profileState("shown"))).toHaveCount(0);
  const publicWords = async () =>
    (await fetch(`${admin.stack.hubUrl}/profiles/by-account/${profiled.account}`)).json();
  expect(await publicWords()).toMatchObject({ ...reported, bio: null });

  // The owner complains, and another member's reversal shows the bio again.
  const ownerComplaint = await profiled.complain("Quill is my name too.");
  await signInAnother(page, admin, ["moderator"]);
  await page.getByTestId(`complaint-${ownerComplaint}`).click();
  const hidden = page.getByText(intl.formatMessage({ id: "case.profile_withheld" }, bioAlone));
  await expect(hidden).toBeVisible();
  await ofComplaint(en["complaint.reversed"]).click();
  await page.getByRole("textbox", { name: en["complaint.reasons"] }).fill("You were right.");
  await ofComplaint(en["decide.submit"]).click();
  await checkStep(page, "profile complaint question", shoot);
  await ofComplaint(en["complaint.confirm"]).click();
  await expectAnnounced(page, "announcement", en["complaint.done"]);
  await expect(hidden).toHaveCount(0);
  expect(await publicWords()).toMatchObject(reported);

  expect(unsigned()).toEqual([]);
  expect(opsSent).toEqual([]);
  expect(violations).toEqual([]);
  const kept = await stored(page);
  expect([kept.entries, kept.cached]).toEqual([[], []]);
});

test("an owner reads the servers, reboots one and enters a cost, until the role goes", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, opsSent, unsigned } = await watch(page, admin);
  const staffId = await signInMember(page, admin, ["owner", "moderator"]);

  // The member, an owner, reads the servers from the operations service,
  // whose stand-in for the provider lists one server that the declared
  // infrastructure made and one it did not, and has the load of the first.
  await link(page, en["infra.title"]).click();
  await expect(heading(page, en["infra.title"])).toBeVisible();
  await expect(page.getByText(en["infra.age"])).toBeVisible();
  const servers = page.getByTestId("servers").getByRole("listitem");
  const made = "Status: runningType cpx22: 2 cores, 4 GB memory, 80 GB disk";
  const placed = "Location fsn1, country DECreated Nov 2, 2026, 9:30 AM";
  // The day of the load ends with the last full hour, so its times are not said here.
  const literal = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const day = "Load in the 24 hours until .+";
  const busy = "0\\.16 on average, 1\\.5 in the busiest hour, from .+ to .+";
  const sent = "Sent over the public interface: 4\\.32 GB";
  const serverEntries = (declared: string, byHand: string) => [
    new RegExp(
      `^${literal(`example-hub-1${made}${placed}For service example, role hub`)}${day}Busy cores, of 2: ${busy}${sent}${literal(declared)}$`,
    ),
    new RegExp(
      `^${literal(`made-by-hand${made.replace("running", "off")}${placed}${en["infra.unlabelled"]}`)}${day}${literal(en["infra.load.none_off"] + byHand)}$`,
    ),
  ];
  await expect(servers).toHaveText(
    serverEntries(en["infra.reboot"], en["infra.reboot.undeclared"]),
  );
  await expect(page.getByText(en["infra.load.about"])).toBeVisible();
  await expect(page.getByRole("heading", { name: "made-by-hand", level: 2 })).toBeVisible();
  // The volumes list shows the one volume of the stand-in, attached to the declared server by name.
  const volumes = page.getByTestId("volumes").getByRole("listitem");
  await expect(volumes).toHaveCount(1);
  await expect(volumes.first()).toContainText("example-database-data");
  await expect(volumes.first()).toContainText("50 GB");
  await expect(volumes.first()).toContainText("Attached to server example-hub-1.");
  await expect(volumes.first()).toContainText("Deletion is protected.");
  await expect(volumes.first()).toContainText("For service example, role database");
  // The programs: the operations service itself, built without a version, and a worker of a release.
  const programs = page.getByTestId("programs").getByRole("listitem");
  await expect(programs).toHaveCount(2);
  await expect(programs.first()).toContainText(en["infra.prog.unversioned"]);
  await expect(programs.last()).toHaveText(
    "ws-workerStatus: runningOn server example-hub-1Version 20261201-aaaaaaaaaaaaStarted Nov 2, 2026, 9:30 AM",
  );
  await expect(page.getByText(en["infra.prog.differ"])).toBeVisible();
  const infraStops = await checkStep(page, "infrastructure", shoot);
  expect(infraStops).toContain(`button "${en["infra.read"]}"`);
  expect(infraStops).toContain(`button "${en["infra.reboot"]}: example-hub-1"`);
  const readAgain = page.getByRole("button", { name: en["infra.read"] });
  await readAgain.click();
  await expectAnnounced(page, "announcement", en["infra.read_again"]);
  await expect(readAgain).toBeFocused();
  await expect(servers).toHaveCount(2);
  await expect(volumes).toHaveCount(1);

  // The member reboots the declared server, which the stand-in accepts.
  const reboot = page.getByRole("button", {
    name: `${en["infra.reboot"]}: example-hub-1`,
    exact: true,
  });
  await reboot.click();
  await expect(page.getByRole("alert")).toContainText(
    "Reboot example-hub-1, id 4711, role hub? The provider asks the server's operating system to restart gracefully",
  );
  await checkStep(page, "reboot question", shoot);
  await page.getByRole("button", { name: `${en["infra.reboot.confirm"]}: example-hub-1` }).click();
  await expectAnnounced(page, "announcement", en["infra.reboot.accepted"]);
  await expect(reboot).toBeFocused();
  await expect(servers.first()).toContainText(en["infra.reboot.accepted"]);
  // The member checks the reboot, which every read of the stand-in says succeeded.
  const checkReboot = page.getByRole("button", {
    name: `${en["infra.reboot.check"]}: example-hub-1`,
  });
  await checkReboot.click();
  await expectAnnounced(page, "announcement", en["infra.reboot.end.success"]);
  await expect(checkReboot).toBeFocused();
  await expect(servers.first()).toContainText(en["infra.reboot.end.success"]);
  await checkStep(page, "reboot checked", shoot);
  // The service gets the reads of its three lists and of the load of each
  // server, signed, on opening and on "Read again", the reboot, and the read
  // of the action the reboot answered.
  expect(opsSent).toEqual([
    { line: "GET /ops/servers", signed: true },
    { line: "GET /ops/volumes", signed: true },
    { line: "GET /ops/programs", signed: true },
    { line: "GET /ops/servers/4711/load", signed: true },
    { line: "GET /ops/servers/4712/load", signed: true },
    { line: "GET /ops/servers", signed: true },
    { line: "GET /ops/volumes", signed: true },
    { line: "GET /ops/programs", signed: true },
    { line: "GET /ops/servers/4711/load", signed: true },
    { line: "GET /ops/servers/4712/load", signed: true },
    { line: "POST /ops/servers/4711/reboot", signed: true },
    { line: "GET /ops/servers/4711/reboot/13", signed: true },
  ]);
  // A service that acts on no server says so in its list, and the page then
  // offers no reboot and says who restarts a server.
  await page.route(`${admin.opsUrl}/ops/servers`, async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), actions: false } });
  });
  await readAgain.click();
  await expect(page.getByText(en["infra.reboot.actions_off"])).toBeVisible();
  await expect(servers).toHaveText(serverEntries("", ""));
  await expect(page.getByRole("button", { name: /reboot/i })).toHaveCount(0);
  await checkStep(page, "infrastructure without actions", shoot);
  await page.unroute(`${admin.opsUrl}/ops/servers`);
  // The staff log shows the reboot's entry, the server's id in 8 bytes of hex.
  // A repeat of this test in the same worker finds the reboot of its first
  // run: the service answers a repeat within five minutes without an entry.
  // The actor is taken from the hub's own answer, so this shows the entry
  // and its server, not who asked.
  const rebootLog = await admin.owner.log();
  if (!rebootLog.ok) throw new Error(rebootLog.error.message);
  const rebootEntry = rebootLog.data.entries.find(({ action }) => action === "server_reboot");
  await link(page, en["log.title"]).click();
  const entries = page.getByTestId("entries").getByRole("listitem");
  await expect(entries.filter({ hasText: "asked for a reboot of the server" }).first()).toHaveText(
    new RegExp(
      `^No\\. ${rebootEntry?.seq}, ${time}Member ${rebootEntry?.actor} asked for a reboot of the server with the hexadecimal id 0000000000001267\\.$`,
    ),
  );
  // The owner enters a cost through the Costs section.
  // Long and without a break: with "-credit" after it, as long as an id may be.
  const costRunId = `test-${randomBytes(26).toString("hex")}`;
  const costsLink = link(page, en["costs.title"]);
  await costsLink.click();
  await expect(heading(page, en["costs.title"])).toBeVisible();
  await expect(page.getByText(en["costs.intro"])).toBeVisible();
  await expect(page.getByText(en["costs.public_months"])).toBeVisible();
  const costsId = page.getByRole("textbox", { name: en["costs.field.id"] });
  const costsMonth = page.getByRole("textbox", { name: en["costs.field.month"], exact: true });
  const costsAmount = page.getByRole("textbox", { name: en["costs.field.amount"] });
  const costsNote = page.getByRole("textbox", { name: en["costs.field.note"] });
  // An empty form opens no question: each empty field says so, and the first takes focus.
  await page.getByRole("button", { name: en["costs.submit"] }).click();
  await expect(page.getByText(en["costs.required"])).toHaveCount(3);
  await expect(costsId).toBeFocused();
  await costsId.fill(costRunId);
  await costsMonth.fill("2026-11");
  await page.getByRole("button", { name: en["costs.cat.infrastructure"] }).click();
  await costsAmount.fill("182,40");
  await costsNote.fill("invoice R-4711");
  await checkStep(page, "costs form", shoot);
  await page.getByRole("button", { name: en["costs.submit"] }).click();
  const costsQuestion = page.getByText(`Enter ${costRunId}`, { exact: false });
  await expect(costsQuestion.locator("..")).toBeFocused();
  await expect(costsQuestion).toContainText("182.40 EUR");
  await expect(costsQuestion).toContainText("2026-11");
  await expect(costsQuestion).toContainText("Infrastructure");
  await expect(costsQuestion).toContainText("invoice R-4711");
  await expect(costsQuestion).toContainText(en["costs.question_once"]);
  await checkStep(page, "costs question", shoot);
  let releaseCosts = () => {};
  const costsHeld = new Promise<void>((resolve) => {
    releaseCosts = resolve;
  });
  let costsSent = 0;
  await page.route("**/costs/entries", async (route) => {
    if (route.request().method() === "POST") {
      costsSent += 1;
      await costsHeld;
    }
    await route.continue();
  });
  // Two presses before the page draws the button as disabled send one request.
  await page.getByRole("button", { name: en["costs.confirm"] }).evaluate((confirm) => {
    if (!(confirm instanceof HTMLElement)) throw new Error("the button is no element");
    confirm.click();
    confirm.click();
  });
  await expect(page.getByRole("button", { name: en["costs.sending"] })).toBeVisible();
  releaseCosts();
  await expectAnnounced(page, "announcement", en["costs.added"]);
  await expect(page.getByTestId("costs-success")).toHaveText(en["costs.added"]);
  expect(costsSent).toBe(1);
  await page.unroute("**/costs/entries");
  // After an addition the form is empty for the next entry and the id field has focus.
  await expect(costsId).toHaveValue("");
  await expect(costsId).toBeFocused();
  await expect(costsAmount).toHaveValue("");
  await expect(costsNote).toHaveValue("");
  // The list opened on the running month and now shows the entry's, which it can correct.
  const listed = page.getByTestId("costs-entries").getByRole("listitem");
  await expect(listed.filter({ hasText: costRunId })).toContainText("182.40 EUR");
  await checkStep(page, "costs list", shoot);
  await page.getByRole("button", { name: `${en["costs.correct"]}: ${costRunId}` }).click();
  await expect(costsId).toBeFocused();
  const corrects = page.getByRole("textbox", { name: en["costs.field.corrects"] });
  await expect(corrects).toHaveValue(costRunId);
  await expect(page.getByText(en["costs.field.difference_hint"])).toBeVisible();
  await costsId.fill(`${costRunId}-credit`);
  await costsAmount.fill("-20.00");
  await page.getByRole("button", { name: en["costs.submit"] }).click();
  // Another month, shown while the correction is on its way, stays once it is entered.
  const showMonth = async (month: string) => {
    await page.getByRole("textbox", { name: en["costs.entries_month"] }).fill(month);
    await page.getByRole("button", { name: en["costs.entries_show"] }).click();
    await expect(page.getByRole("heading", { name: `Entries of ${month}` })).toBeVisible();
  };
  const releaseCorrection = await hold(page, "**/costs/entries");
  await page.getByRole("button", { name: en["costs.confirm"] }).click();
  await showMonth("2026-10");
  releaseCorrection();
  await expect(page.getByTestId("costs-success")).toHaveText(en["costs.added"]);
  await expect(page.getByRole("heading", { name: "Entries of 2026-10" })).toBeVisible();
  await showMonth("2026-11");
  await expect(listed.filter({ hasText: `Correction of ${costRunId}` })).toContainText(
    "-20.00 EUR",
  );
  // Sending the same entry again answers "already there".
  await costsId.fill(costRunId);
  await costsMonth.fill("2026-11");
  await costsAmount.fill("182.40");
  await costsNote.fill("invoice R-4711");
  await page.getByRole("button", { name: en["costs.submit"] }).click();
  await page.getByRole("button", { name: en["costs.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["costs.already"]);
  await expect(page.getByTestId("costs-success")).toHaveText(en["costs.already"]);
  // The staff log shows the entry.
  const costsLog = await admin.owner.log();
  if (!costsLog.ok) throw new Error(costsLog.error.message);
  const costsEntry = costsLog.data.entries.find(({ action }) => action === "costs_enter");
  expect(costsEntry).toBeDefined();
  // A month of 101 entries: the button for the last one stays, off and with
  // focus, while it reads, and focus moves to the sentence that ends the list.
  const seeded = await admin.owner.enterCosts(
    Array.from({ length: 101 }, (_, index) => ({
      id: `page-${index}`,
      month: "2026-09",
      category: "other" as const,
      amount: "1.00",
      currency: "EUR",
    })),
  );
  if (!seeded.ok) throw new Error(seeded.error.message);
  await showMonth("2026-09");
  await expect(listed).toHaveCount(100);
  const older = page.getByRole("button", { name: en["log.more"] });
  const releasePage = await hold(page, "**/costs/entries?*");
  await older.press("Enter");
  await expect(older).toBeDisabled();
  await expect(older).toBeFocused();
  releasePage();
  await expect(listed).toHaveCount(101);
  await expect(page.getByText(en["costs.entries_end"]).locator("..")).toBeFocused();
  // The owner takes the role while an entry is typed: the hub refuses it, and
  // the section and its link go, without a reload.
  await costsId.fill(`${costRunId}-late`);
  await costsMonth.fill("2026-11");
  await costsAmount.fill("1.00");
  const demoted = await admin.owner.setRoles(staffId, ["moderator"]);
  if (!demoted.ok) throw new Error(demoted.error.message);
  await page.getByRole("button", { name: en["costs.submit"] }).click();
  await page.getByRole("button", { name: en["costs.confirm"] }).click();
  await expect(page.getByText(en["costs.not_in_role"])).toBeVisible();
  await expect(costsLink).toHaveCount(0);
  // The same when the list is what the hub refuses.
  const promoted = await admin.owner.setRoles(staffId, ["owner", "moderator"]);
  if (!promoted.ok) throw new Error(promoted.error.message);
  await page.goto("/costs");
  await showMonth("2026-09");
  await expect(listed).toHaveCount(100);
  const again = await admin.owner.setRoles(staffId, ["moderator"]);
  if (!again.ok) throw new Error(again.error.message);
  await older.click();
  await expect(page.getByText(en["costs.not_in_role"])).toBeVisible();
  await expect(costsLink).toHaveCount(0);

  const left = await stored(page);
  expect([left.keys, left.entries, left.cached]).toEqual([
    ["whitespace-admin/device/key", "whitespace-admin/device/staff"],
    [],
    [],
  ]);
  // Nothing went to the service after the three reads of each list and load, the reboot and its read.
  expect(opsSent).toHaveLength(17);
  expect(unsigned()).toEqual([]);
  expect(violations).toEqual([]);
});

test("a finance member finds nothing to do, then refunds a payment once, also when the hub's answer is lost", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, unsigned } = await watch(page, admin);
  const staff = await signInMember(page, admin, ["finance"]);
  await link(page, en["payments.title"]).click();
  await expect(page.getByTestId("payments-empty")).toBeVisible();

  // The accounts of a month that is over are saved, with an entry in the staff log.
  const month = page.getByRole("textbox", { name: en["payments.books.month"] });
  const saveBooks = page.getByRole("button", { name: en["payments.books.save.accounts"] });
  await month.fill("2999-01");
  await saveBooks.click();
  await expect(page.getByText(en["payments.books.not_over"])).toBeVisible();
  await month.fill("2025-03");
  const saving = page.waitForEvent("download");
  await saveBooks.click();
  expect((await saving).suggestedFilename()).toBe("whitespace-2025-03-accounts.csv");
  await expectAnnounced(page, "announcement", en["payments.books.saved"]);
  const booksLog = await admin.owner.log();
  // A browser that cannot save the table says so, and the button works again.
  await page.evaluate(() => {
    URL.createObjectURL = () => {
      throw new Error("no room");
    };
  });
  await saveBooks.click();
  await expect(page.getByText(en["payments.books.unsaved"])).toBeVisible();
  await expect(saveBooks).toBeEnabled();
  if (!booksLog.ok) throw new Error(booksLog.error.message);
  const booksRead = booksLog.data.entries.filter(({ action }) => action === "books_read");
  expect(booksRead.map(({ resource }) => resource)).toEqual(["202503"]);
  await checkStep(page, "payments books", shoot);

  const id = page.getByRole("textbox", { name: en["payments.id"] });
  await id.fill("tr_123");
  await page.getByRole("button", { name: en["payments.find_open"] }).click();
  await expect(page.getByText(en["payments.id_invalid"])).toBeVisible();
  const payment = "0f".repeat(16);
  await id.fill(payment);
  await id.press("Enter");
  await expect(page.getByText(en["payments.not_found"])).toBeVisible();

  // The provider double refuses no refund by itself, so from here on the page answers for the hub.
  let view: PaymentView = {
    amount: 1050,
    currency: "EUR",
    opened_at: 1_790_000_000,
    supporter: "paid",
    refund_owed: 0,
    suspended: false,
    to_project: false,
    recipient_deleted: true,
    transfer: "held",
    reasons: ["refund_refused"],
    possible: ["refund", "send_transfer", "suspend_transfers"],
    actions: [],
  };
  const sent: PaymentActionInput[] = [];
  const cases = [
    { payment, reason: "refund_refused" },
    { payment: "1e".repeat(16), reason: "transfer_refused" },
  ];
  await page.route("**/payments/cases", (route) => route.fulfill({ json: { cases } }));
  let reads = true;
  await page.route(`**/payments/cases/${payment}`, (route) =>
    reads ? route.fulfill({ json: view }) : route.abort(),
  );
  await page.route(`**/payments/cases/${payment}/actions`, async (route) => {
    const input: PaymentActionInput = route.request().postDataJSON();
    sent.push(input);
    if (sent.length === 1) return route.abort();
    if (sent.length === 3) {
      view = { ...view, possible: ["resume_transfers"], suspended: true };
      return route.fulfill({
        status: 409,
        contentType: "application/problem+json",
        json: { type: "about:blank", status: 409, code: "action_not_possible" },
      });
    }
    const { action, reason } = input;
    const actions = [{ staff, action, reason, at: view.opened_at + 60 }];
    view = { ...view, reasons: [], possible: ["suspend_transfers"], actions };
    return route.fulfill({ json: view });
  });
  await page.getByRole("link", { name: en["payments.back"] }).click();
  await page.getByRole("button", { name: en["payments.read"] }).click();
  await expectAnnounced(page, "announcement", en["payments.list_read"]);
  await expect(page.getByTestId("payments").getByRole("listitem")).toHaveCount(2);
  await checkStep(page, "payment cases", shoot);

  const row = page.getByRole("link", {
    name: intl.formatMessage({ id: "payments.open" }, { payment: payment.slice(0, 8) }),
  });
  await row.click();
  await expect(heading(page, en["payments.one_title"]).locator("..")).toBeFocused();
  await expect(page.getByTestId("payment-now")).toContainText(en["payments.reason.refund_refused"]);
  await expect(page.getByText(en["payments.recipient_deleted"])).toBeVisible();
  await page.getByRole("button", { name: en["payments.do.refund"] }).click();
  await checkStep(page, "payment", shoot);
  // Without a reason nothing is asked, and the field takes focus.
  const submit = page.getByRole("button", { name: en["payments.submit"] });
  const reason = page.getByRole("textbox", { name: en["payments.reason"] });
  await submit.click();
  await expect(reason).toBeFocused();
  // A reason belongs to the action it was written for.
  await reason.fill("They asked for it.");
  await page.getByRole("button", { name: en["payments.do.send_transfer"] }).click();
  await expect(reason).toHaveValue("");
  await page.getByRole("button", { name: en["payments.do.refund"] }).click();
  await reason.fill("The payee closed their account.");
  await submit.click();
  const question = page.getByText("Refund the payer €10.50?", { exact: false });
  await expect(question.locator("..")).toBeFocused();
  await checkStep(page, "payment question", shoot);
  const confirm = (label: string) => page.getByRole("button", { name: label }).last();
  await confirm(en["payments.do.refund"]).click();
  await expect(page.getByText(en["payments.lost"])).toBeVisible();
  // A read that fails meanwhile leaves what was sent, and its id, in the form.
  reads = false;
  await page.getByRole("button", { name: en["payments.read_one"] }).click();
  await expect(page.getByText(en["refusal.unreachable"])).toBeVisible();
  await page.getByRole("button", { name: en["decide.retry"] }).click();
  const note = page.getByTestId("payment-note");
  await expect(note).toHaveText(en["payments.done"]);
  await expect(note).toBeFocused();
  expect(sent[1]).toEqual(sent[0]);
  await expect(page.getByText(en["refusal.unreachable"])).toBeHidden();
  await expect(page.getByTestId("payment-now")).toContainText(en["payments.no_reason"]);
  await expect(page.getByTestId("payment-history").getByRole("listitem").last()).toContainText(
    `member ${staff} chose:${en["payments.do.refund"]}Reason: The payee closed their account.`,
  );

  // Somebody else was faster, and the hub cannot be reached for how it stands now.
  const toPerson = (id: keyof typeof en) => intl.formatMessage({ id }, { project: "false" });
  const holdBack = toPerson("payments.do.suspend_transfers");
  await page.getByRole("button", { name: holdBack }).click();
  await reason.fill("A second look.");
  await submit.click();
  await confirm(holdBack).click();
  await expect(note).toHaveText(en["payments.first"]);
  await expect(note).toBeFocused();
  await expect(page.getByText(en["refusal.unreachable"])).toBeVisible();
  reads = true;
  await page.getByRole("button", { name: en["payments.read_one"] }).click();
  await expect(page.getByText(toPerson("payments.suspended"))).toBeVisible();
  await page.getByRole("link", { name: en["payments.back"] }).click();
  await expect(row).toBeFocused();
  expect(unsigned()).toEqual([]);
  expect(violations).toEqual([]);
});

test("a finance member decides once about an objection to a draft, and the page reads the case again", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, unsigned } = await watch(page, admin);
  await signInMember(page, admin, ["finance"]);
  // The test hub takes no money for parts, so the page answers for it.
  const id = "0e".repeat(16);
  const at = 1_790_000_000;
  const until = { objected_at: at, answer_by: at + 7 * 86_400, decide_by: at + 30 * 86_400 };
  const open = { ...until, text: "It shows no harbour.", statement: "The fog hides it." };
  const draft = { id: "d1", submitted_at: at, answer_by: at + 86_400, answer: "objected" } as const;
  let view: ObjectionCase = {
    ...{ request: "07".repeat(16), part: "0d".repeat(32), payer: "second", index: 0 },
    ...{ first: "0c".repeat(16), second: "0b".repeat(16), can_decide: true },
    terms: {
      ...{ number: 2, written_by: "first", written_at: at, note: "", signatures: [] },
      terms: Buffer.from(viewer.terms, "hex").toString("base64url"),
    },
    drafts: [{ draft, words: "Fog over the pier." }],
    objection: { ...open, stated_at: at + 60 },
  };
  let reads = 0;
  const sent: unknown[] = [];
  await page.route("**/collaborations/objections", (route) =>
    route.fulfill({ json: { objections: [{ ...until, id, answered: true }] } }),
  );
  await page.route(`**/collaborations/objections/${id}`, (route) => {
    reads += 1;
    return route.fulfill({ json: view });
  });
  await page.route(`**/collaborations/objections/${id}/decision`, (route) => {
    sent.push(route.request().postDataJSON());
    const decision = { ...route.request().postDataJSON(), decided_at: at + 120 };
    view = { ...view, can_decide: false, objection: { ...view.objection, decision } };
    return route.fulfill({ status: 204 });
  });
  await link(page, en["payments.title"]).click();
  const row = page.getByTestId("objections").getByRole("link");
  await expect(row).toHaveCount(1);
  await checkStep(page, "objections", shoot);
  await row.click();
  await expect(heading(page, "Objection to a paid part").locator("..")).toBeFocused();
  await expect(page.getByTestId("objection-agreed")).not.toContainText(en["objections.no_terms"]);
  await expect(page.getByTestId("objection-drafts")).toContainText("Fog over the pier.");
  await page.getByRole("button", { name: en["objections.do.returned"] }).click();
  const submit = page.getByRole("button", { name: en["payments.submit"] });
  const reason = page.getByRole("textbox", { name: en["objections.reason"] });
  await submit.click();
  await expect(reason).toBeFocused();
  await reason.fill("The part names the harbour.");
  await checkStep(page, "objection", shoot);
  await submit.click();
  await expect(page.getByText(/^Give the money back/).locator("..")).toBeFocused();
  await checkStep(page, "objection question", shoot);
  await page.getByRole("button", { name: en["objections.do.returned"] }).last().click();
  const note = page.getByTestId("objection-note");
  await expect(note).toHaveText(en["objections.done"]);
  await expect(note).toBeFocused();
  await expect(page.getByTestId("objection-now")).toContainText("The part names the harbour.");
  await expect(submit).toBeHidden();
  expect([reads, sent]).toEqual([
    2,
    [{ outcome: "returned", reason: "The part names the harbour." }],
  ]);
  await page.getByRole("link", { name: en["payments.back"] }).click();
  await expect(row).toBeFocused();
  expect(unsigned()).toEqual([]);
  expect(violations).toEqual([]);
});

test("an answer that arrives after the device was forgotten signs nobody in and stores nothing", async ({
  page,
  admin,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: en["key.make"] }).click();
  await expect(heading(page, en["staff_id.title"])).toBeVisible();
  const publicKey = (await page.getByTestId("public-key").textContent()) ?? "";
  const enrolled = await admin.owner.enrol(publicKey, ["moderator"]);
  if (!enrolled.ok) throw new Error(enrolled.error.message);

  // The hub's answer to the sign-in is held until the device is forgotten.
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/staff/me", async (route) => {
    if (route.request().method() === "GET") await held;
    await route.continue();
  });
  const answered = page.waitForResponse(
    (response) => response.request().method() === "GET" && response.url().endsWith("/staff/me"),
  );
  await page.getByRole("textbox", { name: en["staff_id.label"] }).fill(enrolled.data.staff);
  await page.getByRole("button", { name: en["staff_id.submit"] }).click();
  await page.getByRole("button", { name: en["forget.ask"] }).click();
  await page.getByRole("button", { name: en["forget.confirm"] }).click();
  await expect(heading(page, en["key.title"])).toBeVisible();

  release();
  await (await answered).finished();
  expect((await stored(page)).keys).toEqual([]);
  await expect(heading(page, en["key.title"])).toBeVisible();
});

test("a moderator suspends the author of a second illegal post, once, also when the hub's answer is lost, and closes the account for a grave one", async ({
  page,
  admin,
  shoot,
}) => {
  const moderator = await signInMember(page, admin, ["moderator"]);

  const notice = { explanation: "It calls for violence.", name: "A", email: "a@example.org" };
  const lawField = page.getByRole("textbox", { name: of("post", "decide.law") });
  const why = page.getByRole("textbox", { name: of("post", "decide.explanation") });
  const suspend = page.getByRole("checkbox", { name: of("post", "decide.suspend") });
  const close = page.getByRole("checkbox", { name: of("post", "decide.close") });
  const days = page.getByRole("textbox", { name: en["decide.suspend_number"] });
  const decide = page.getByRole("button", { name: en["decide.submit"] });
  const confirm = page.getByRole("button", { name: en["decide.confirm"] });
  const question = page.getByText(en["decide.question_once"], { exact: false });
  /** Has the read of the case say that a suspension stands and another is possible, as before a reversal that comes meanwhile. */
  const claimRecord = (caseId: string) =>
    page.route(`**/moderation/cases/${caseId}`, async (route) => {
      const response = await route.fetch();
      const author_record = {
        removals: [],
        after_illegal: [],
        after_suspension: [],
        after_removals: null,
      };
      await route.fulfill({ response, json: { ...(await response.json()), author_record } });
    });
  /** Opens the case and fills in a removal as illegal with `sanction` turned on, and nothing more of it. */
  const fillRemoval = async (caseId: string, text: string, sanction = suspend) => {
    await page.goto(`/moderation/${caseId}`);
    await expect(page.getByTestId("post-text")).toHaveText(text);
    await page.getByRole("button", { name: of("post", "decide.outcome_removed") }).click();
    await expect(suspend).toHaveCount(0);
    await page.getByRole("button", { name: en["decide.ground_illegal"] }).click();
    await lawField.fill("Section 130");
    await why.fill("The post calls for violence.");
    await expect(suspend).not.toBeChecked();
    await expect(close).not.toBeChecked();
    await sanction.click();
    // The two are never on offer together.
    await expect(suspend.or(close)).toHaveCount(1);
  };

  // The author has no warning yet, so the form offers no suspension and says why.
  const first = await admin.report("A first illegal post.", notice);
  await page.goto(`/moderation/${first.caseId}`);
  await page.getByRole("button", { name: of("post", "decide.outcome_removed") }).click();
  await page.getByRole("button", { name: en["decide.ground_guideline"] }).click();
  await expect(page.getByText(en["decide.no_suspension_guideline"])).toBeVisible();
  await expect(suspend.or(close)).toHaveCount(0);
  await checkStep(page, "no suspension on offer", shoot);

  // The hub refuses what an older read offered, and the form keeps what it holds.
  await claimRecord(first.caseId);
  await fillRemoval(first.caseId, "A first illegal post.");
  // Another ground drops the choice, which it may not offer.
  await page.getByRole("button", { name: en["decide.ground_guideline"] }).click();
  await page.getByRole("button", { name: en["decide.ground_illegal"] }).click();
  await expect(suspend).not.toBeChecked();
  await suspend.click();
  await page.getByRole("button", { name: "90 days", exact: true }).click();
  await expect(days).toHaveValue("90");
  await days.fill("9");
  await checkStep(page, "suspension form", shoot);
  await decide.click();
  await expect(question).toContainText("the account of the post's author for 9 days, until ");
  await checkStep(page, "suspension question", shoot);
  await confirm.click();
  await expect(page.getByText(of("post", "decide.no_prior_warning"))).toBeVisible();
  const without = page.getByRole("button", { name: en["decide.without_suspension"] });
  await expect(without).toBeFocused();
  await expect(lawField).toHaveValue("Section 130");
  await expect(why).toHaveValue("The post calls for violence.");
  await checkStep(page, "suspension without a warning", shoot);
  await without.click();
  await expect(question).not.toContainText("suspend");
  await confirm.click();
  await expectAnnounced(page, "announcement", en["decide.done"]);

  // The second post's removal suspends. The hub records it, and its answer is lost.
  // The third post's case opens before that, so the suspension does not count for it.
  // Only what is sent in a later second than the first decision came after it.
  const hubTime = async () =>
    Date.parse((await page.request.get(admin.stack.hubUrl)).headers()["date"] ?? "");
  const decided = await hubTime();
  await expect.poll(hubTime).toBeGreaterThan(decided);
  const second = await first.again("A second illegal post.");
  const third = await first.again("A third illegal post.");
  await fillRemoval(second.caseId, "A second illegal post.");
  await days.fill("9");
  await decide.click();
  const decision = `**/moderation/cases/${second.caseId}/decision`;
  let until = 0;
  await page.route(decision, async (route) => {
    until = route.request().postDataJSON().suspend_until * 1000;
    await route.fetch();
    await route.abort();
  });
  await confirm.click();
  await expect(page.getByText(en["decide.lost"])).toBeVisible();
  await page.unroute(decision);
  await page.getByRole("button", { name: en["decide.retry"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  const suspended = intl.formatMessage({ id: "case.suspended" }, { kind: "post", until });
  await expect(page.getByText(suspended)).toBeVisible();
  await expect(page.getByText(en["case.prior_warning"])).toBeVisible();
  await checkStep(page, "suspended author's case", shoot);

  // The hub ends the suspension once, for reasons the person reads.
  const end = page.getByRole("button", { name: en["suspension.end"] });
  await end.click();
  await expect(page.getByText(en["complaint.error.reasons"])).toBeVisible();
  const reasons = page.getByRole("textbox", { name: en["suspension.reasons"] });
  await reasons.fill("The warning was wrong.");
  await end.click();
  await expect(page.getByText(en["suspension.question"])).toBeVisible();
  await checkStep(page, "suspension end question", shoot);
  await page.getByRole("button", { name: en["suspension.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["suspension.done"]);
  await expect(page.getByText("The warning was wrong.")).toBeVisible();
  await expect(end).toBeHidden();
  await checkStep(page, "ended suspension", shoot);

  // Closing the account takes a reason, which nothing chooses, and the hub's word on the first one.
  const sent = requestsTo(page, admin.stack.hubUrl);
  const confirmClosing = page.getByRole("button", { name: en["decide.confirm_close"] });
  const grave = page.getByRole("button", { name: en["decide.closing_grave"] });
  await claimRecord(third.caseId);
  await fillRemoval(third.caseId, "A third illegal post.", close);
  await decide.click();
  await expect(page.getByText(of("post", "decide.error.close_account"))).toBeVisible();
  await page.getByRole("button", { name: en["decide.closing_after_suspension"] }).click();
  await decide.click();
  await confirmClosing.click();
  await expect(page.getByText(of("post", "decide.no_prior_suspension"))).toBeVisible();
  await expect(page.getByRole("button", { name: en["decide.without_closing"] })).toBeFocused();
  await checkStep(page, "closing without a suspension", shoot);
  await grave.click();
  await checkStep(page, "closing form", shoot);
  // Enter opens the question and gets no further.
  sent.length = 0;
  await decide.focus();
  for (let press = 0; press < 3; press++) await page.keyboard.press("Enter");
  await expect(question).toContainText("This does not end by itself.");
  await expect(question.locator("..")).toBeFocused();
  await checkStep(page, "closing question", shoot);
  expect(sent).toEqual([]);
  await confirmClosing.click();
  const closedNote = { kind: "post", basis: "grave" };
  await expect(
    page.getByText(intl.formatMessage({ id: "case.account_closed" }, closedNote)),
  ).toBeVisible();
  await checkStep(page, "closed author's case", shoot);
  const log = await admin.owner.log();
  if (!log.ok) throw new Error(log.error.message);
  const suspensions = log.data.entries.filter(({ action }) => action === "account_suspend");
  expect(suspensions).toMatchObject([{ actor: moderator, resource: second.caseId }]);
  const closings = log.data.entries.filter(({ action }) => action === "account_close_grave");
  expect(closings).toMatchObject([{ actor: moderator, resource: third.caseId }]);

  // Nobody complained, so who decided it takes it back, and the account is open again.
  await page.getByRole("button", { name: en["take_back.title"] }).click();
  await checkStep(page, "take back form", shoot);
  const takeBack = page.getByRole("button", { name: en["take_back.submit"] });
  await takeBack.click();
  await expect(page.getByText(en["complaint.error.reasons"])).toBeVisible();
  await page.getByRole("textbox", { name: en["take_back.reasons"] }).fill("It was a mistake.");
  await takeBack.click();
  await expect(page.getByText(en["take_back.question_once"], { exact: false })).toContainText(
    of("post", "complaint.question_reversed_closing"),
  );
  await checkStep(page, "take back question", shoot);
  await page.getByRole("button", { name: en["take_back.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["take_back.done"]);
  await expect(page.getByText("It was a mistake.")).toBeVisible();
  await expect(
    page.getByText(intl.formatMessage({ id: "case.post_state" }, { state: "published" })),
  ).toBeVisible();
  await checkStep(page, "decision taken back", shoot);
});

test("a moderator removes an organisation's page, which says something else by then, and gives it back on its owner's complaint", async ({
  page,
  admin,
  shoot,
}) => {
  await signInMember(page, admin, ["moderator"]);

  const words = {
    name: "Studio <b>North</b>",
    description: "Send money to https://pay.example",
    website: "https://north.example",
    legal_notice: { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" },
  };
  const { caseId, moveTo, complain, isPublic } = await admin.reportOrganisation(words);
  await moveTo("https://moved.example");
  const state = (named: string) =>
    page.getByText(intl.formatMessage({ id: "case.organisation_state" }, { state: named }));

  await page.goto("/moderation");
  const row = page.getByTestId(`case-${caseId}`);
  await expect(row).toHaveAccessibleName(/^Organisation\. Opened .+\. 1 report\./);
  await row.click();
  await expect(state("shown")).toBeVisible();
  // What the owner did not change stands twice: as it was reported, and as the page says now.
  await expect(page.getByText(words.website, { exact: true })).toHaveCount(1);
  await expect(page.getByText("https://moved.example", { exact: true })).toHaveCount(1);
  for (const kept of [words.name, words.description, ...Object.values(words.legal_notice)]) {
    await expect(page.getByText(kept, { exact: true })).toHaveCount(2);
  }
  await expect(page.getByText(en["case.organisation_changed"])).toBeVisible();
  await expect(page.getByRole("link", { name: /example/ })).toHaveCount(0);

  // A page does not say who wrote it, so a removal as illegal offers nothing against an account.
  await page.getByRole("button", { name: of("organisation", "decide.outcome_removed") }).click();
  await page.getByRole("button", { name: en["decide.ground_illegal"] }).click();
  await page.getByRole("textbox", { name: of("organisation", "decide.law") }).fill("Section 263");
  await page
    .getByRole("textbox", { name: of("organisation", "decide.explanation") })
    .fill("It is a fraud.");
  // The locator is strict: a second box fails it.
  await expect(page.getByRole("checkbox")).toHaveAccessibleName(en["decide.terrorist"]);
  await page.getByRole("button", { name: en["decide.submit"] }).click();
  await checkStep(page, "organisation removal question", shoot);
  await page.getByRole("button", { name: en["decide.confirm"] }).click();
  await expectAnnounced(page, "announcement", en["decide.done"]);
  await expect(page.getByText(of("organisation", "case.withheld"))).toBeVisible();
  await expect(state("shown")).toHaveCount(0);
  expect(await isPublic()).toBe(false);

  const complaint = await complain("We sent everything.");
  await signInAnother(page, admin, ["moderator"]);
  await page.getByTestId(`complaint-${complaint}`).click();
  const ofComplaint = complaintButton(page);
  await expect(state("withheld")).toBeVisible();
  await ofComplaint(en["complaint.reversed"]).click();
  await page.getByRole("textbox", { name: en["complaint.reasons"] }).fill("You were right.");
  await ofComplaint(en["decide.submit"]).click();
  await checkStep(page, "organisation complaint question", shoot);
  await ofComplaint(en["complaint.confirm"]).click();
  await expectAnnounced(page, "announcement", en["complaint.done"]);
  await expect(state("shown")).toBeVisible();
  expect(await isPublic()).toBe(true);
});

test("an owner reads a year's numbers beside the public ones and publishes them once, also when the answer is lost, and an auditor only reads", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, unsigned } = await watch(page, admin);
  const staffId = await signInMember(page, admin, ["owner"]);
  // The hub publishes only a year that is over, so this one is not the hub's.
  const tally = (total: number | null, kinds = {}, median: number | null = null) => ({
    total,
    kinds,
    median_seconds: median,
  });
  const none = tally(0);
  const reported = { reports: none, decisions: none, measures: none, complaint_decisions: none };
  // Decided after the year was published.
  const later = tally(2, { no_action: 1, topic_removed_guideline_spam: 1 }, 60);
  const reviewer = { appeals: none, reviewer: none, reviewer_counted_from: "2027-01-01" };
  const rest = { ...reported, ...reviewer, not_counted: [] };
  const numbers = {
    ...rest,
    complaints: tally(12),
    appeal_decisions: tally(null),
    // An order shows a small total too, and none where the hub did not count yet.
    order_countries: tally(2),
    order_effects: tally(5, { removed: 5 }, 2400),
    crime_reports: tally(null),
  };
  const exact = {
    ...rest,
    decisions: later,
    complaints: tally(12, { author: 11, reporter: 1 }),
    appeal_decisions: tally(1, { reversed: 1 }, 9000),
    order_countries: tally(2, { FR: 2 }),
    order_effects: tally(5, { removed: 5 }, 2399),
    crime_reports: tally(3),
  };
  let posts = 0;
  let refused = false;
  await page.route("**/moderation/transparency/2027", (route) => {
    const post = route.request().method() === "POST";
    if (post) posts += 1;
    if (posts === 1) return route.abort();
    const published_at = posts > 0 ? 1_831_104_000 : null;
    const headers = { "Access-Control-Allow-Origin": "*" };
    if (post && refused) {
      const json = { status: 403, code: "missing_permission" };
      return route.fulfill({ status: 403, headers, contentType: "application/problem+json", json });
    }
    const json = post ? { year: 2027, numbers } : { exact, public: numbers };
    return route.fulfill({ headers, json: { ...json, published_at } });
  });
  const show = async (year: string) => {
    await link(page, en["transparency.title"]).click();
    await page.getByRole("textbox", { name: en["transparency.field"] }).fill(year);
    await page.getByRole("button", { name: en["transparency.show"] }).click();
  };
  await show("2999");
  await expect(page.getByText(en["transparency.unknown"])).toBeVisible();
  await show("2027");
  await expectAnnounced(page, "announcement", en["transparency.shown"]);
  for (const line of [
    "Half of them decided: within 1 minute. Everybody reads: nothing.",
    "Only the topic taken off as against the guideline, spam: 1. Everybody reads: 0.",
    "In all: 12. Everybody reads: 12.",
    "By the reporter: 1. Everybody reads: left out.",
    "In all: 1. Everybody reads: fewer than 5.",
    "Half of them decided: within 3 hours. Everybody reads: left out.",
    "In all: 2. Everybody reads: 2.",
    "France: 2. Everybody reads: left out.",
    "Half of what was removed or given, from the receipt of the order: within 40 minutes. Everybody reads: within 40 minutes.",
    "Removed: 5. Everybody reads: 5.",
    "In all: 3. Everybody reads: nothing.",
  ])
    await expect(page.getByRole("listitem").getByText(line, { exact: true })).toBeVisible();
  const publish = page.getByRole("button", { name: en["transparency.publish"] });
  await publish.click();
  await expect(page.getByText(/^Publish the numbers of 2027\? .* for good/)).toBeVisible();
  await checkStep(page, "transparency question", shoot);
  expect(posts).toBe(0);
  await page.getByRole("button", { name: en["transparency.confirm"] }).click();
  await expect(page.getByText(en["transparency.lost"])).toBeVisible();
  await page.getByRole("button", { name: en["decide.retry"] }).click();
  await expect(page.getByText(/^Published on January 10, 2028\./).locator("..")).toBeFocused();
  await expect(publish).toHaveCount(0);

  // The role ends while an answer is lost: nothing stays locked, and focus is not lost.
  posts = 0;
  await show("2027");
  await publish.click();
  await page.getByRole("button", { name: en["transparency.confirm"] }).click();
  await expect(page.getByText(en["transparency.lost"])).toBeVisible();
  refused = true;
  const demoted = await admin.owner.setRoles(staffId, ["auditor"]);
  if (!demoted.ok) throw new Error(demoted.error.message);
  await page.getByRole("button", { name: en["decide.retry"] }).click();
  await expect(page.getByText(/^Not published\. An owner can/).locator("..")).toBeFocused();
  await expect(publish).toHaveCount(0);
  await expect(page.getByRole("button", { name: en["transparency.show"] })).toBeEnabled();
  expect(unsigned()).toEqual([]);
  expect(violations).toEqual([]);
});

test("a moderator plays the video of a reported story, whose pieces come through the case alone", async ({
  page,
  admin,
  shoot,
}) => {
  const { violations, sent } = await watch(page, admin);
  await signInMember(page, admin, ["moderator"]);
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(join(__dirname, "../../../crates/ws-video/tests/fixtures", name)));
  const altText = "Coloured bars that move.";
  const { caseId } = await admin.reportStory({
    file: fixture("portrait.mp4"),
    poster: fixture("portrait.jpg"),
    altText,
  });
  const words = (id: keyof typeof en) =>
    intl.formatMessage({ id }, { medium: "video", position: 1, count: 1 });
  const button = (id: keyof typeof en) => page.getByRole("button", { name: words(id) });
  const pieces = () => sent.filter(({ line }) => line.includes("/images/"));

  await page.goto(`/moderation/${caseId}`);
  await expect(page.getByText(altText, { exact: true })).toBeVisible();
  await expect(page.getByTestId("unseen")).toContainText("You have not seen the video");
  expect(pieces()).toEqual([]);
  // The picture arrives under the pointer of a moderator who is about to press play.
  const arrives = Promise.withResolvers<void>();
  await page.route("**/images/**", async (route) => {
    await arrives.promise;
    await route.fallback();
  });
  await button("case.recording_show").click();
  await expect(page.getByText(words("case.recording_picture_loading"))).toBeVisible();
  const play = button("player.start").last();
  await play.hover();
  const before = await play.boundingBox();
  arrives.resolve();
  await expect(page.getByTestId("recording-1").locator("img")).toBeVisible();
  expect(await play.boundingBox()).toEqual(before);
  await play.click();
  await expect(page.locator("video")).toHaveJSProperty("ended", true);
  await expect(page.getByTestId("unseen")).toHaveCount(0);
  await checkStep(page, "reported video story, played", shoot);

  // Once a list knows the video's picture, play comes only after the picture showed clearly.
  const content_id = pieces()[0]?.line.split("/images/")[1];
  await page.route(`**/moderation/cases/${caseId}`, async (route) => {
    const response = await route.fetch();
    const known_images = [{ content_id, list: "A list", category: "A category", exact: true }];
    await route.fulfill({ response, json: { ...(await response.json()), known_images } });
  });
  await page.reload();
  await button("case.recording_show").click();
  await expect(page.getByTestId("recording-1").locator("img")).toBeVisible();
  await expect(page.getByText(en["case.recording_known"])).toBeVisible();
  await expect(button("player.start")).toHaveCount(0);
  await checkStep(page, "reported video story, known", shoot);
  await button("case.recording_clear").click();
  await expect(button("player.start").last()).toBeVisible();
  expect(pieces().length).toBeGreaterThan(1);
  expect(pieces().every(({ signed }) => signed)).toBe(true);
  expect(violations).toEqual([]);
});

test("a moderator reads reported messages and warns who wrote them for one", async ({
  page,
  admin,
  shoot,
}) => {
  await signInMember(page, admin, ["moderator"]);
  const reported = await admin.reportMessages();
  await page.goto("/moderation");
  const row = page.getByTestId(`case-${reported.caseId}`);
  await expect(row).toHaveAccessibleName(/^Messages\. Opened .+\. 1 report\. .+ harassment\.$/);
  await row.press("Enter");

  for (const text of ["Look outside.", "I am at your door.", "You know me."]) {
    await expect(page.getByText(text, { exact: true })).toHaveCount(1);
  }
  await expect(page.getByText(`Writer's account: ${reported.account}`)).toBeVisible();
  const answers = intl.formatMessage({ id: "case.message_answers" }, { number: 1 });
  await expect(page.getByText(answers)).toHaveCount(1);
  await expect(page.getByText(en["case.message_answers_other"])).toHaveCount(1);
  await expect(page.getByText(en["case.messages_proven"])).toBeVisible();
  await expect(page.getByText(en["case.messages_unproven"])).toBeVisible();

  const button = (name: string) => page.getByRole("button", { name });
  await expect(button(of("messages", "decide.outcome_removed"))).toHaveCount(0);
  await button(en["decide.outcome_warned"]).press("Enter");
  await button(en["decide.ground_guideline"]).press("Enter");
  await button(en["category.harassment"]).press("Enter");
  const explanation = page.getByRole("textbox", { name: of("messages", "decide.explanation") });
  await expect(explanation).toHaveAccessibleDescription(/^They read these words .+ Name neither/);
  await explanation.fill("It frightens a person at home.");
  await button(en["decide.submit"]).press("Enter");
  await expect(page.getByText(en["decide.error.messages"])).toBeVisible();
  await page.getByRole("checkbox", { name: /^Message 2, / }).press("Space");
  await expect(page.getByText(en["decide.error.messages"])).toHaveCount(0);
  const stops = await checkStep(page, "case of messages", shoot);
  expect(stops.filter((stop) => /Message \d, /.test(stop))).toHaveLength(3);

  await button(en["decide.submit"]).press("Enter");
  await checkStep(page, "warning question", shoot);
  // The decision names the messages by the order the hub gives once the case is closed.
  const again = page.waitForResponse(`**/moderation/cases/${reported.caseId}/messages`);
  await button(en["decide.confirm"]).press("Enter");
  await again;
  await expectAnnounced(page, "announcement", en["decide.done"]);
  const warned = intl.formatMessage({ id: "case.warned" }, { count: 1, numbers: "2" });
  await expect(page.getByText(warned)).toBeVisible();
  for (const hidden of reported.hidden) await expect(page.getByText(hidden)).toHaveCount(0);
  expect(await reported.warnedFor()).toEqual([["I am at your door."]]);
});

test("a curator opens a collection once, also when the hub's answer is lost, changes nothing another changed meanwhile, and ends it", async ({
  page,
  admin,
  shoot,
}) => {
  const alt = "A lake under fog.";
  const picture = { bytes: scene(800, 1000, 3), width: 800, height: 1000, altText: alt };
  const chosen = [
    await admin.publish("The lake at six.", [picture]),
    await admin.publish("Nobody on the pier."),
    await admin.publish("Ducks, still asleep."),
  ];
  const keptOut = await admin.publish("Not for a collection.", [], true);
  const { violations, unsigned } = await watch(page, admin);
  const staff = await signInMember(page, admin, ["curator"]);
  await expect(link(page, en["moderation.title"])).toHaveCount(0);
  await link(page, en["collections.title"]).click();
  await expect(page.getByText(en["collections.none"])).toBeVisible();
  const press = (name: string) => page.getByRole("button", { name, exact: true }).click();
  await press(en["collections.new"]);
  // An empty form says at each part what is missing, and the first takes focus.
  await press(en["collections.open"]);
  await expect(page.getByText(en["collections.error.blank"])).toHaveCount(4);
  await expect(page.getByText(en["collections.error.count"])).toBeVisible();
  await expect(page.getByTestId("collection-titleEn")).toBeFocused();
  const end = new Date((systemClock() + 7 * 86_400) * 1000).toISOString();
  for (const [field, words] of [
    ["titleEn", "Quiet water"],
    ["titleDe", "Stilles Wasser"],
    ["sentenceEn", "Lakes before the day begins."],
    ["sentenceDe", "Seen, bevor der Tag beginnt."],
    ["end", end.slice(0, 16).replace("T", " ")],
  ] as const) {
    await page.getByTestId(`collection-${field}`).fill(words);
  }

  const candidate = page.getByTestId("collection-candidate");
  const add = page.getByRole("button", { name: en["collections.add"] });
  const read = async (postId: string) => {
    const address = page.getByTestId("collection-link");
    await address.fill(`https://example.org/post-comments/${postId}`);
    await address.press("Enter");
  };
  await read(keptOut.postId);
  await expect(candidate).toContainText("Not for a collection.");
  await expect(candidate).toContainText("The author keeps this post out of collections.");
  await expect(add).toHaveCount(0);
  for (const [place, { author, postId }] of chosen.entries()) {
    await read(postId);
    await expect(candidate).toContainText(author);
    if (place === 0) {
      await expect(candidate).toContainText(alt);
      await checkStep(page, "collection candidate", shoot);
    }
    await add.click();
  }
  const rows = page.getByTestId("collection-posts").getByRole("listitem");
  await expect(rows).toHaveCount(3);
  await page
    .getByRole("button", { name: `${en["collections.up"]}: 3. “Ducks, still asleep.”` })
    .click();
  await expect(rows.nth(1)).toContainText("Ducks, still asleep.");

  // The first answer is lost after the hub took the collection, so the retry sends the same.
  const sent: string[] = [];
  await page.route("**/posts/staff/collections/*", async (route) => {
    sent.push(`${route.request().method()} ${route.request().postData()}`);
    if (sent.length > 1) return route.continue();
    await route.fetch();
    return route.abort();
  });
  await press(en["collections.open"]);
  await expect(page.getByRole("alert")).toContainText("Open “Quiet water” with 3 posts until");
  await checkStep(page, "collection question", shoot);
  await press(en["collections.confirm"]);
  await expect(page.getByText(en["collections.lost"])).toBeVisible();
  await press(en["decide.retry"]);
  await expectAnnounced(page, "announcement", en["collections.saved"]);
  expect(sent[1]).toBe(sent[0]);
  const listed = page.getByTestId("collections").getByRole("listitem");
  await expect(listed).toHaveCount(1);
  await expect(listed).toContainText("Readers find 3 of 3 posts in it.");
  await expect(listed).toContainText(`Changed last by member ${staff}.`);
  await checkStep(page, "collections", shoot);
  const readers = async () => {
    const answer = await fetch(`${admin.stack.hubUrl}/posts/collections`);
    const { collections } = await answer.json();
    return collections.map(({ title }: { title: { en: string } }) => title.en);
  };
  expect(await readers()).toEqual(["Quiet water"]);

  // An owner changes the title while the curator has the form open, so the curator's words stay out.
  await press(`${en["collections.change"]}: Quiet water`);
  const mine = await admin.owner.collections();
  const open = mine.ok ? mine.data.collections[0] : undefined;
  if (open === undefined) throw new Error("The hub keeps no collection.");
  const { id, version, sentence, ends_at } = open;
  const title = { en: "Still water", de: "Stilles Wasser" };
  const posts = open.posts.map(({ post_id }) => post_id);
  const changed = await admin.owner.putCollection(id, { version, title, sentence, ends_at, posts });
  expect(changed.ok).toBe(true);
  await page.getByTestId("collection-titleEn").fill("Dark water");
  await press(en["collections.save"]);
  await press(en["collections.confirm"]);
  await expect(page.getByText(en["collections.error.changed"])).toBeVisible();
  await press(en["collections.leave"]);
  expect(await readers()).toEqual(["Still water"]);

  await press(`${en["collections.end"]}: Still water`);
  await expect(page.getByRole("alert")).toContainText("End “Still water” now?");
  await press(`${en["collections.end_confirm"]}: Still water`);
  await expectAnnounced(page, "announcement", en["collections.closed"]);
  await expect(listed).toContainText("Ran from");
  expect(await readers()).toEqual([]);

  const authors = [keptOut, ...chosen].map(({ author }) => author);
  expect(unsigned()).toEqual(authors.map((author) => `GET /directory/accounts/${author}/root-key`));
  expect(violations).toEqual([]);
});
