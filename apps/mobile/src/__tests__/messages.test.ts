import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { type MessageFormatElement, parse, TYPE } from "@formatjs/icu-messageformat-parser";
import { SUPPORTED_LOCALES } from "@whitespace/i18n";

const dir = join(__dirname, "../../../../packages/i18n/messages");
const read = (file: string) =>
  JSON.parse(readFileSync(join(dir, file), "utf8")) as Record<string, string>;
const files = readdirSync(dir).filter((f) => f.endsWith(".json"));
const catalogs = Object.fromEntries(files.map((f) => [f.replace(/\.json$/, ""), read(f)]));
const source = read("en.json");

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
  it("has one file per supported locale and no others", () => {
    expect(Object.keys(catalogs).sort()).toEqual([...SUPPORTED_LOCALES].sort());
  });

  it.each(Object.keys(catalogs))("%s has exactly the keys of en", (locale) => {
    expect(Object.keys(catalogs[locale] ?? {}).sort()).toEqual(Object.keys(source).sort());
  });

  it.each(Object.keys(catalogs))("%s has only valid ICU messages", (locale) => {
    for (const [id, message] of Object.entries(catalogs[locale] ?? {})) {
      expect(() => parse(message, { requiresOtherClause: true })).not.toThrow();
      expect(message.trim()).not.toBe("");
      // Same arguments of the same kinds as English, so the values passed in
      // code fit every language.
      const { source: expected, translation: actual } = compareArguments(source[id] ?? "", message);
      expect({ id, args: actual }).toEqual({ id, args: expected });
    }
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
