import { readFileSync } from "node:fs";
import { basename, join } from "node:path";
import type { Page } from "@playwright/test";
import { ModuleKind, ScriptTarget, transpileModule } from "typescript";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";
import { openAccount, openApp, openProfile, signedInAccount, signOut } from "../support/app";
import { stored } from "../support/storage";

/** The store and what it imports. No screen opens the store yet, so the app's pages load it from here. */
const SOURCES = [
  "src/session/indexedDbMessages.ts",
  "src/session/indexedDb.ts",
  "../../packages/crypto/src/messageStore.ts",
];

const storeOf = (tab: Page) =>
  tab.evaluateHandle(async (path) => {
    const module: typeof import("../../src/session/indexedDbMessages") = await import(path);
    return new module.IndexedDbMessageStore(indexedDB);
  }, "/store/indexedDbMessages");

test("two tabs share the rows of the conversations, and a sign-out leaves none @desktop", async ({
  page,
  context,
}) => {
  await context.route("**/store/*", async (route) => {
    const name = basename(new URL(route.request().url()).pathname, ".ts");
    const source = SOURCES.find((path) => basename(path, ".ts") === name) ?? name;
    const { outputText } = transpileModule(readFileSync(join(appDir, source), "utf8"), {
      compilerOptions: { module: ModuleKind.ESNext, target: ScriptTarget.ESNext },
    });
    const body = outputText.replace("@whitespace/crypto/message-store", "./messageStore");
    await route.fulfill({ contentType: "text/javascript", body });
  });
  await signedInAccount(page);
  const second = await context.newPage();
  await openApp(second);
  const tabs = [await storeOf(page), await storeOf(second)];

  // Both write at once: one write counts, and all of it.
  const wrote = tabs.map((tab, n) =>
    tab.evaluate(
      (store, value) =>
        store.write("d1", null, new Map(["head", "ab", "message-1"].map((name) => [name, value]))),
      new Uint8Array([n]),
    ),
  );
  const winner = (await Promise.all(wrote)).indexOf(true);
  expect(await Promise.all(wrote)).toEqual([winner === 0, winner === 1]);
  for (const tab of tabs) {
    const rows = await tab.evaluate(async (store) => ({
      loaded: [...(await store.load("d1"))].map(([name, row]) => `${name} ${row}`),
      read: (await store.read("d1", ["message-1", "message-2"])).map(String),
      other: (await store.load("d2")).size,
    }));
    expect(rows).toEqual({
      loaded: [`ab ${winner}`, `head ${winner}`],
      read: [String(winner), "null"],
      other: 0,
    });
  }
  expect((await stored(page)).keys).toContain("whitespace-messages/rows/d1,message-1");

  await openProfile(page);
  await openAccount(page);
  await signOut(page);
  await expect
    .poll(async () => (await stored(page)).keys.filter((key) => key.includes("messages/rows")))
    .toEqual([]);
});
