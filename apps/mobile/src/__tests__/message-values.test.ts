// Guards against a sentence that misses a value. The type check does not see
// it, and the screen then shows the sentence with its braces.
//
// The check reads each `formatMessage({ id })` of both apps, with every id
// that stands there as a string, also in a condition, and reports the values
// the English message names and the call does not pass.
//
// Limits: it passes over an id that a variable or a template literal holds,
// and values that a variable or a spread holds.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { type MessageFormatElement, parse, TYPE } from "@formatjs/icu-messageformat-parser";
import ts from "typescript";

const root = join(__dirname, "../../../..");
const catalog = (path: string): Record<string, string> =>
  JSON.parse(readFileSync(join(root, "packages/i18n/messages", path), "utf8"));
const messages = {
  ...catalog("en.json"),
  ...catalog("phone/en.json"),
  ...catalog("start/en.json"),
  ...catalog("admin/en.json"),
};

/** The names of the values that a message needs, also those in its branches. */
function namesIn(elements: MessageFormatElement[]): string[] {
  return elements.flatMap((element) => {
    switch (element.type) {
      case TYPE.literal:
      case TYPE.pound:
        return [];
      case TYPE.plural:
      case TYPE.select:
        return [
          element.value,
          ...Object.values(element.options).flatMap(({ value }) => namesIn(value)),
        ];
      case TYPE.tag:
        return [element.value, ...namesIn(element.children)];
      default:
        return [element.value];
    }
  });
}

/** Every string that an expression can come to, as far as they stand in it. */
function stringsIn(node: ts.Expression): string[] {
  if (ts.isStringLiteralLike(node)) return [node.text];
  if (ts.isParenthesizedExpression(node)) return stringsIn(node.expression);
  if (ts.isConditionalExpression(node))
    return [...stringsIn(node.whenTrue), ...stringsIn(node.whenFalse)];
  return [];
}

/** The names that a call passes, or `null` if they do not stand there. */
function passedBy(values: ts.Expression | undefined): Set<string> | null {
  if (values === undefined) return new Set();
  if (!ts.isObjectLiteralExpression(values)) return null;
  const names = values.properties.flatMap(({ name }) =>
    name !== undefined && (ts.isIdentifier(name) || ts.isStringLiteral(name)) ? [name.text] : [],
  );
  return names.length === values.properties.length ? new Set(names) : null;
}

function missingValues(path: string, source: string): string[] {
  const file = ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const findings: string[] = [];
  const visit = (node: ts.Node) => {
    ts.forEachChild(node, visit);
    if (!ts.isCallExpression(node) || !ts.isPropertyAccessExpression(node.expression)) return;
    const [descriptor, values] = node.arguments;
    if (node.expression.name.text !== "formatMessage" || descriptor === undefined) return;
    if (!ts.isObjectLiteralExpression(descriptor)) return;
    const passed = passedBy(values);
    if (passed === null) return;
    const { line } = file.getLineAndCharacterOfPosition(node.getStart(file));
    for (const property of descriptor.properties) {
      if (!ts.isPropertyAssignment(property) || property.name.getText(file) !== "id") continue;
      for (const id of stringsIn(property.initializer))
        for (const name of new Set(namesIn(parse(messages[id] ?? ""))))
          if (!passed.has(name)) findings.push(`${path}:${line + 1}: ${id} lacks ${name}`);
    }
  };
  visit(file);
  return findings;
}

const sourcesUnder = (folder: string): string[] =>
  readdirSync(folder, { recursive: true, encoding: "utf8" })
    .filter((path) => /\.tsx?$/.test(path) && !path.includes("__tests__"))
    .map((path) => join(folder, path));

it.each(["apps/mobile/src", "apps/admin/src"])("%s passes every value a sentence needs", (app) => {
  const files = sourcesUnder(join(root, app));
  expect(files.length).toBeGreaterThan(0);
  const read = (path: string) => missingValues(relative(root, path), readFileSync(path, "utf8"));
  expect(files.flatMap(read)).toEqual([]);
});

it("finds a value that is missing, in a condition too, and passes over what does not stand there", () => {
  const id = '"collaborations.partnership.pay"';
  const lacks = "a.tsx:1: collaborations.partnership.pay lacks amount";
  for (const [call, findings] of [
    [`intl.formatMessage({ id: ${id} })`, [lacks]],
    [`intl.formatMessage({ id: open ? "common.cancel" : ${id} }, { who })`, [lacks]],
    [`intl.formatMessage({ id: ${id} }, { amount })`, []],
    [`intl.formatMessage({ id: ${id} }, { ...values })`, []],
    [`intl.formatMessage({ id: ${id} }, values)`, []],
  ] as const)
    expect(missingValues("a.tsx", call)).toEqual(findings);
});
