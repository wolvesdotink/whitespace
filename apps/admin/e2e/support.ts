// Steps that more than one file of this suite takes.

import type { Page } from "@playwright/test";
import en from "../../../packages/i18n/messages/admin/en.json";
import { type Admin, expect } from "./fixtures";

export const heading = (page: Page, text: string) =>
  page.getByRole("heading", { name: text, level: 1 });

export const link = (page: Page, name: string) =>
  page.getByRole("navigation").getByRole("link", { name, exact: true });

export const press = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true }).click();

/** Makes a key on the page, has the owner enrol it with `roles`, and signs in. Answers the staff id. */
export async function signInMember(
  page: Page,
  admin: Admin,
  roles: Parameters<Admin["owner"]["enrol"]>[1],
): Promise<string> {
  await page.goto(admin.stack.url);
  await page.getByRole("button", { name: en["key.make"] }).click();
  await expect(heading(page, en["staff_id.title"])).toBeVisible();
  const publicKey = (await page.getByTestId("public-key").textContent()) ?? "";
  const enrolled = await admin.owner.enrol(publicKey, roles);
  if (!enrolled.ok) throw new Error(enrolled.error.message);
  await page.getByRole("textbox", { name: en["staff_id.label"] }).fill(enrolled.data.staff);
  await page.getByRole("button", { name: en["staff_id.submit"] }).click();
  await expect(heading(page, en["home.title"])).toBeVisible();
  return enrolled.data.staff;
}

/**
 * Forgets the member who is signed in on the page and signs in a new one with
 * `roles`, on the moderation page: a hub with an owner lets nobody decide a
 * complaint about their own decision. Answers the staff id.
 */
export async function signInAnother(
  page: Page,
  admin: Admin,
  roles: Parameters<typeof signInMember>[2],
): Promise<string> {
  await page.getByRole("button", { name: en["forget.ask"] }).click();
  await page.getByRole("button", { name: en["forget.confirm"] }).click();
  await expect(heading(page, en["key.title"])).toBeVisible();
  const staffId = await signInMember(page, admin, roles);
  await link(page, en["moderation.title"]).click();
  await expect(heading(page, en["moderation.title"])).toBeVisible();
  return staffId;
}
