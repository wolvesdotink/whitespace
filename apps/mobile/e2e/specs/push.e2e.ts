// Being told of a sign-in: the real worker, registered from the export, and
// a real hub. Two things are stand-ins. The suite reaches no push service,
// so `PushManager` hands out an address and the browser's debugger delivers
// the empty push; the hub runs no event handlers, so it sends none. And the
// headless shell has no notifications: it calls them denied whatever the
// test grants, so the worker's call is recorded instead.

import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectTabs,
  newProfile,
  openApp,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({
  hubEnv: { WS_WEB_PUSH_KEY: "11".repeat(32), WS_WEB_PUSH_CONTACT: "https://example.org" },
  serviceWorkers: "allow",
  messages: true,
});

test("a browser that turned pushes on shows one for a sign-in elsewhere, and it leads to the devices", async ({
  page,
  context,
  newContext,
  shoot,
}) => {
  const check = async (name: string) => {
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  await context.grantPermissions(["notifications"]);
  await page.addInitScript(() => {
    Object.defineProperty(Notification, "permission", { value: "granted" });
    let held: { endpoint: string; unsubscribe: () => Promise<boolean> } | null = null;
    const unsubscribe = async () => {
      held = null;
      return true;
    };
    Object.assign(PushManager.prototype, {
      getSubscription: async () => held,
      subscribe: async () => {
        held ??= { endpoint: "https://fcm.googleapis.com/fcm/send/stand-in", unsubscribe };
        return held;
      },
    });
  });
  const profile = newProfile();
  await openApp(page);
  await createAccount(page);
  const phrase = await confirmRecovery(page);
  await chooseProfile(page, profile);
  await expect(page.getByTestId("push-offer")).toBeVisible();
  await check("offer of a push");

  const cdp = await context.newCDPSession(page);
  const registered = new Promise<{ registrationId: string; scopeURL: string }>((resolve) => {
    cdp.on("ServiceWorker.workerRegistrationUpdated", ({ registrations: [first] }) => {
      if (first !== undefined) resolve(first);
    });
  });
  await cdp.send("ServiceWorker.enable");
  await page.getByRole("button", { name: text("push.turnOn") }).click();
  await expect(page.getByTestId("push-offer")).toHaveCount(0);
  const { registrationId, scopeURL } = await registered;
  const { origin } = new URL(page.url());
  expect(scopeURL).toBe(`${origin}/`);

  const other = await (await newContext()).newPage();
  await openApp(other);
  await other.getByRole("link", { name: text("welcome.signIn") }).click();
  await other.getByTestId("phrase").fill(phrase);
  await other.getByRole("button", { name: text("signIn.submit") }).click();
  await expectTabs(other);

  const [worker] = context.serviceWorkers();
  if (worker === undefined) throw new Error("no worker runs");
  await worker.evaluate(() => {
    const shown: unknown[] = [];
    const showNotification = async (title: string, { body }: NotificationOptions) =>
      shown.push({ title, body });
    Object.assign(Reflect.get(globalThis, "registration"), { shown, showNotification });
  });
  await cdp.send("ServiceWorker.deliverPushMessage", { origin, registrationId, data: "" });
  await expect
    .poll(() => worker.evaluate(() => Reflect.get(globalThis, "registration").shown))
    .toEqual([{ title: text("push.title"), body: text("push.body") }]);

  await worker.evaluate(() => {
    const notification = { close: () => {} };
    // Without a real press the browser refuses to bring the page to the front.
    const waitUntil = (done: Promise<unknown>) => done.catch(() => {});
    dispatchEvent(Object.assign(new Event("notificationclick"), { notification, waitUntil }));
  });
  await expect(page).toHaveURL("/signed-in-devices");
  await expect(page.getByTestId("device")).toHaveCount(2);
  await expect(page.getByTestId("account-notice")).toBeVisible();
  await check("devices after a sign-in elsewhere");
  // Without an open page the worker opens this address in a new one.
  await page.reload();
  await expect(page.getByTestId("device")).toHaveCount(2);
  await page.getByRole("button", { name: text("devices.dismiss") }).click();
  await expect(page.getByTestId("account-notice")).toHaveCount(0);

  await page.getByRole("button", { name: text("common.back") }).click();
  await expect(page.getByTestId("account")).toBeVisible();
  await page.getByRole("link", { name: text("messagePush.link") }).click();
  await expect(page.getByTestId("news-choice-now")).toHaveText(text("news.offNow"));
  await page.getByRole("button", { name: text("news.daily") }).click();
  await expect(page.getByTestId("news-choice-now")).toHaveText(text("news.dailyNow"));
  await page.getByRole("button", { name: text("news.changeHour") }).click();
  await expect(page.getByTestId("news-hours").getByRole("button")).toHaveCount(24);
  await expect(page.getByTestId("message-push-choice-now")).toHaveText(text("messagePush.offNow"));
  await page.getByRole("button", { name: text("messagePush.on"), exact: true }).click();
  await expect(page.getByTestId("message-push-choice-now")).toHaveText(text("messagePush.onNow"));
  await check("news once a day, with its hours, and messages");
  await page.getByRole("button", { name: text("common.back") }).click();
  await expect(page.getByTestId("account")).toBeVisible();
  const removed = page.waitForResponse(
    (answer) =>
      answer.request().method() === "DELETE" && answer.url().endsWith("/notifications/push"),
  );
  await page.getByRole("button", { name: text("push.turnOff") }).click();
  expect((await removed).status()).toBe(204);
  await expect(page.getByText(text("push.off"))).toBeVisible();
  await check("account with the push off");
});
