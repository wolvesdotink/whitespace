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

/** Collects the argument names a message uses, including nested ones. */
function argumentsOf(elements: MessageFormatElement[], into = new Set<string>()): Set<string> {
  for (const el of elements) {
    if (el.type === TYPE.literal || el.type === TYPE.pound) continue;
    into.add(el.value);
    if (el.type === TYPE.plural || el.type === TYPE.select) {
      for (const option of Object.values(el.options)) argumentsOf(option.value, into);
    }
    if (el.type === TYPE.tag) argumentsOf(el.children, into);
  }
  return into;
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
      // Same placeholders as English, so values passed in code reach every language.
      const expected = argumentsOf(parse(source[id] ?? ""));
      expect({ id, args: [...argumentsOf(parse(message))].sort() }).toEqual({
        id,
        args: [...expected].sort(),
      });
    }
  });

  it("fails on a broken ICU message", () => {
    expect(() => parse("{count, plural, one {# post}}", { requiresOtherClause: true })).toThrow();
    expect(() => parse("{count, plural, other {# posts}")).toThrow();
  });
});
