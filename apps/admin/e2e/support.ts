// Steps that more than one file of this suite takes.

import type { Page } from "@playwright/test";
import en from "../../../packages/i18n/messages/admin/en.json";
import { type Admin, expect } from "./fixtures";

export const heading = (page: Page, text: string) =>
  page.getByRole("heading", { name: text, level: 1 });

export const link = (page: Page, name: string) =>
  page.getByRole("navigation").getByRole("link", { name, exact: true });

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
