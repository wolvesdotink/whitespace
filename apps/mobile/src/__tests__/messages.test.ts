import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { type MessageFormatElement, parse, TYPE } from "@formatjs/icu-messageformat-parser";
import { MESSAGES, SUPPORTED_LOCALES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { NAMED_LABELS } from "../i18n/namedLabels";

const dir = join(__dirname, "../../../../packages/i18n/messages");
/** The catalogues of a folder by locale. */
function catalogsIn(folder: string): Record<string, Record<string, string>> {
  const files = readdirSync(folder).filter((f) => f.endsWith(".json"));
  return Object.fromEntries(
    files.map((f) => [
      f.replace(/\.json$/, ""),
      JSON.parse(readFileSync(join(folder, f), "utf8")) as Record<string, string>,
    ]),
  );
}
const apps = {
  app: catalogsIn(dir),
  phone: catalogsIn(join(dir, "phone")),
  start: catalogsIn(join(dir, "start")),
  "admin app": catalogsIn(join(dir, "admin")),
};

const KIND: Record<number, string> = {
  [TYPE.argument]: "argument",
  [TYPE.number]: "number",
  [TYPE.date]: "date",
  [TYPE.time]: "time",
  [TYPE.tag]: "tag",
};

/**
 * Lists every argument a message uses, with its ICU kind, including arguments
 * nested in plural, select and tag branches. The kind tells the caller what to
 * pass: a number, a Date, a string, or a function for a tag.
 *
 * Number, date and time styles such as `long` or `::currency/EUR` are left
 * out. They change how a value looks, not what the caller passes, so a
 * translation may pick another one. Select keys are kept, because the caller
 * passes one of them. Plural keys are left out, because each language has its
 * own plural categories.
 */
function argumentsOf(elements: MessageFormatElement[], into = new Set<string>()): Set<string> {
  for (const el of elements) {
    if (el.type === TYPE.literal || el.type === TYPE.pound) continue;
    if (el.type === TYPE.plural) {
      into.add(`${el.value}: ${el.pluralType === "ordinal" ? "selectordinal" : "plural"}`);
    } else if (el.type === TYPE.select) {
      into.add(`${el.value}: select [${Object.keys(el.options).sort().join("|")}]`);
    } else {
      into.add(`${el.value}: ${KIND[el.type]}`);
    }
    if (el.type === TYPE.plural || el.type === TYPE.select) {
      for (const option of Object.values(el.options)) argumentsOf(option.value, into);
    }
    if (el.type === TYPE.tag) argumentsOf(el.children, into);
  }
  return into;
}

/** Returns the arguments of two messages, sorted, for comparison. */
function compareArguments(source: string, translation: string) {
  return {
    source: [...argumentsOf(parse(source))].sort(),
    translation: [...argumentsOf(parse(translation))].sort(),
  };
}

describe("message files", () => {
  it.each(Object.entries(apps))(
    "has one file per supported locale and no others for the %s",
    (_, files) => {
      expect(Object.keys(files).sort()).toEqual([...SUPPORTED_LOCALES].sort());
    },
  );

  it("gives each button a name for screen readers that holds the words of its label, in every language", () => {
    const missing: string[] = [];
    for (const [locale, messages] of Object.entries(MESSAGES)) {
      const intl = createIntl({ locale, messages });
      for (const { label, name } of Object.values(NAMED_LABELS)) {
        // Every argument of the name stands for a value the screen passes.
        const values = Object.fromEntries(
          [...argumentsOf(parse(MESSAGES.en[name]))].map((argument) => [
            argument.split(":")[0],
            "VALUE",
          ]),
        );
        const shown = intl.formatMessage({ id: label });
        const heard = intl.formatMessage({ id: name }, values);
        if (!heard.includes(shown)) missing.push(`${locale} ${name}: "${heard}" lacks "${shown}"`);
      }
    }
    expect(missing).toEqual([]);
  });

  // The phone builds show the same texts. Only these speak of a browser: the
  // web build alone shows those of `web`, and the others name both.
  it("speaks of the device, not of a browser, in every text a phone can show", () => {
    const web = ["unavailable.wasm", "unavailable.storage", "recovery.pointEvict"];
    web.push(
      "unavailable.old",
      "image.failed.oldBrowser",
      "passkey.signIn.phone",
      "keptStories.browser",
      "camera.whyBrowser",
      "devices.blockHere",
      "camera.refusedBrowser",
      "scan.whyBrowser",
      "scan.refusedBrowser",
      "wayBack.browser",
      "compose.recording.refused.elsewhere",
    );
    const allowed = [...web, "recovery.notKept", "timeline.unsupported"];
    allowed.push("stories.unsupported", "organisationPage.open", "openReport.addressIntro");
    allowed.push("push.off", "push.on", "push.denied", "push.homeScreen", "news.whoLearns");
    allowed.push("collaborations.draft.notPlayedYet");
    const wrong = Object.entries(MESSAGES).flatMap(([locale, messages]) =>
      Object.entries(messages)
        .filter(([id, text]) => /browser/i.test(text) && !allowed.some((a) => id.startsWith(a)))
        .map(([id]) => `${locale} ${id}`),
    );
    expect(wrong).toEqual([]);
  });

  it("calls the platform by its name, never a hub, in every text of the app", () => {
    const wrong = Object.entries(MESSAGES).flatMap(([locale, messages]) =>
      Object.entries(messages)
        .filter(([, text]) => /\bhub\b/i.test(text))
        .map(([id]) => `${locale} ${id}`),
    );
    expect(wrong).toEqual([]);
  });

  // They say what becomes of what a person published, so whoever published a
  // video must not read of photos alone.
  it("names videos beside photos wherever it says who can still open or keep them", () => {
    const wrong = Object.entries(MESSAGES).flatMap(([locale, messages]) =>
      (
        [
          ...(["readers.limitPhoto", "statements.mediaKept", "postMenu.confirm"] as const),
          ...(["stories.deleteConfirm", "highlights.takeOffConfirm"] as const),
          ...(["deleteAccount.goesData", "deleteAccount.goesMedia"] as const),
          ...(["exportData.holds.posts", "exportData.leavesOut"] as const),
          ...(["exportData.voice.posts", "exportData.voice.leavesOut"] as const),
          ...(["footprint.explain", "footprint.voice.explain"] as const),
          ...(["footprint.storageNote", "footprint.voice.storageNote"] as const),
        ] as const
      )
        .filter((id) => !/(ph|f)oto[^{}]*video/i.test(messages[id].replace(/other {.*/s, "")))
        .map((id) => `${locale} ${id}`),
    );
    expect(wrong).toEqual([]);
  });

  const locales = Object.entries(apps).flatMap(([app, files]) =>
    Object.entries(files).map(([locale, messages]) => ({
      app,
      locale,
      messages,
      en: files["en"] ?? {},
    })),
  );

  it.each(locales)("$locale of the $app has exactly the keys of en", ({ messages, en }) => {
    expect(Object.keys(messages).sort()).toEqual(Object.keys(en).sort());
  });

  it.each(locales)("$locale of the $app has only valid ICU messages", ({ messages, en }) => {
    for (const [id, message] of Object.entries(messages)) {
      expect(() => parse(message, { requiresOtherClause: true })).not.toThrow();
      expect(message.trim()).not.toBe("");
      // Same arguments of the same kinds as English, so the values passed in
      // code fit every language.
      const { source: expected, translation: actual } = compareArguments(en[id] ?? "", message);
      expect({ id, args: actual }).toEqual({ id, args: expected });
    }
  });

  it("has no key in two of the app's folders", () => {
    const ids = [apps.app, apps.phone, apps.start].flatMap(({ en }) => Object.keys(en ?? {}));
    expect(ids.filter((id, index) => ids.indexOf(id) !== index)).toEqual([]);
  });

  it("reports an argument that changes kind", () => {
    const differ = (source: string, translation: string) => {
      const { source: a, translation: b } = compareArguments(source, translation);
      return JSON.stringify(a) !== JSON.stringify(b);
    };
    const date = "Today is {today, date, long}.";
    expect(differ(date, "Heute ist <today>Montag</today>.")).toBe(true);
    expect(differ(date, "Heute ist {today}.")).toBe(true);
    expect(differ(date, "Heute ist {today, time, short}.")).toBe(true);
    expect(differ(date, "Heute ist {today, number}.")).toBe(true);
    expect(differ("{n, plural, other {#}}", "{n, selectordinal, other {#}}")).toBe(true);
    expect(differ("{g, select, a {x} other {y}}", "{g, select, b {x} other {y}}")).toBe(true);
    // An argument inside a branch counts too.
    expect(
      differ("{n, plural, other {# by {name}}}", "{n, plural, other {# von <name>x</name>}}"),
    ).toBe(true);
    // Styles and plural categories may differ between languages.
    expect(differ(date, "Heute ist {today, date, ::yyyyMMMMd}.")).toBe(false);
    expect(
      differ("{n, plural, one {# post} other {# posts}}", "{n, plural, =0 {none} other {#}}"),
    ).toBe(false);
  });

  it("fails on a broken ICU message", () => {
    expect(() => parse("{count, plural, one {# post}}", { requiresOtherClause: true })).toThrow();
    expect(() => parse("{count, plural, other {# posts}")).toThrow();
  });
});
