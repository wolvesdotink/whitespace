// Guards against user-facing text written straight into components. Every
// string a user sees must come from the translation layer.
//
// The check parses each .tsx file under src/, apps/admin/src and
// packages/ui/src (tests excluded) and reports:
// - text between JSX tags, such as <Text>Hello</Text>
// - string literals as JSX children, such as <Text>{"Hello"}</Text>
// - string literals in props that users see or hear, such as accessibilityLabel
// - string literals in navigation options that users see, such as title.
//   Navigation options are the object given to an `options` or
//   `screenOptions` prop, the object an arrow function in such a prop returns,
//   and the object passed to `setOptions`. A `title` key in any other object,
//   such as a data object, is not checked.
//
// Limits: it does not follow values through variables, constants, function
// calls or template literals with placeholders, and it does not read .ts files.
// Navigation options built in a variable or returned from a function body with
// a return statement are not checked.
// A string that reaches the screen by those routes passes unnoticed, so code
// review still matters. Text without letters, such as "·" or "-", is allowed.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import ts from "typescript";

const VISIBLE_PROPS = new Set([
  "accessibilityHint",
  "accessibilityLabel",
  "alt",
  "aria-description",
  "aria-label",
  "aria-placeholder",
  "aria-valuetext",
  "label",
  "placeholder",
  "title",
]);

const VISIBLE_OPTIONS = new Set([
  "drawerLabel",
  "headerBackTitle",
  "headerTitle",
  "tabBarAccessibilityLabel",
  "tabBarLabel",
  "title",
]);

const OPTIONS_PROPS = new Set(["options", "screenOptions"]);

const hasLetter = (text: string) => /\p{L}/u.test(text);

function isStringLiteral(
  node: ts.Node,
): node is ts.StringLiteral | ts.NoSubstitutionTemplateLiteral {
  return ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node);
}

/** Skips parentheses around an expression, upwards. */
function outerParent(node: ts.Node): ts.Node {
  let parent = node.parent;
  while (ts.isParenthesizedExpression(parent)) parent = parent.parent;
  return parent;
}

/** Skips parentheses around an expression, downwards. */
function unwrap(node: ts.Expression): ts.Expression {
  let inner = node;
  while (ts.isParenthesizedExpression(inner)) inner = inner.expression;
  return inner;
}

/** Tells whether an object literal holds navigation options. See the top of this file. */
function isNavigationOptions(object: ts.ObjectLiteralExpression, file: ts.SourceFile): boolean {
  let parent = outerParent(object);
  if (ts.isArrowFunction(parent)) parent = outerParent(parent);
  if (ts.isJsxExpression(parent)) {
    const attribute = parent.parent;
    return ts.isJsxAttribute(attribute) && OPTIONS_PROPS.has(attribute.name.getText(file));
  }
  return (
    ts.isCallExpression(parent) &&
    parent.arguments.some((argument) => unwrap(argument) === object) &&
    ts.isPropertyAccessExpression(parent.expression) &&
    parent.expression.name.text === "setOptions"
  );
}

function findHardcodedStrings(fileName: string, source: string): string[] {
  const file = ts.createSourceFile(
    fileName,
    source,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  const findings: string[] = [];
  const report = (node: ts.Node, text: string) => {
    const { line } = file.getLineAndCharacterOfPosition(node.getStart(file));
    findings.push(`${fileName}:${line + 1}: ${JSON.stringify(text.trim())}`);
  };

  const visit = (node: ts.Node) => {
    if (ts.isJsxText(node) && hasLetter(node.text)) {
      report(node, node.text);
    } else if (
      ts.isJsxExpression(node) &&
      node.expression &&
      isStringLiteral(node.expression) &&
      hasLetter(node.expression.text)
    ) {
      const parent = node.parent;
      const isVisibleProp =
        ts.isJsxAttribute(parent) && VISIBLE_PROPS.has(parent.name.getText(file));
      if (!ts.isJsxAttribute(parent) || isVisibleProp) {
        report(node, node.expression.text);
      }
    } else if (
      ts.isJsxAttribute(node) &&
      node.initializer &&
      ts.isStringLiteral(node.initializer) &&
      VISIBLE_PROPS.has(node.name.getText(file)) &&
      hasLetter(node.initializer.text)
    ) {
      report(node, node.initializer.text);
    } else if (
      ts.isPropertyAssignment(node) &&
      VISIBLE_OPTIONS.has(node.name.getText(file)) &&
      ts.isObjectLiteralExpression(node.parent) &&
      isNavigationOptions(node.parent, file) &&
      isStringLiteral(node.initializer) &&
      hasLetter(node.initializer.text)
    ) {
      report(node, node.initializer.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(file);
  return findings;
}

function tsxFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "__tests__" ? [] : tsxFiles(path);
    return entry.name.endsWith(".tsx") && !entry.name.includes(".test.") ? [path] : [];
  });
}

describe("hardcoded user-facing strings", () => {
  // The app, the admin app, and the design system both build on. The design
  // system must hold no user-facing text at all: callers pass it in, translated.
  const roots = {
    app: join(__dirname, ".."),
    "admin app": join(__dirname, "../../../admin/src"),
    "design system": join(__dirname, "../../../../packages/ui/src"),
  };

  it.each(Object.entries(roots))("finds none in the components of the %s", (_, root) => {
    const files = tsxFiles(root);
    expect(files.length).toBeGreaterThan(0);
    const findings = files.flatMap((path) =>
      findHardcodedStrings(relative(root, path), readFileSync(path, "utf8")),
    );
    expect(findings).toEqual([]);
  });

  it("catches the patterns it claims to catch", () => {
    const source = `
      export function A() {
        navigation.setOptions({ headerTitle: "Settings" });
        navigation.setOptions(({ title: "Wrapped" }));
        return (
          <View accessibilityLabel="Close">
            <Stack.Screen options={{ title: "Home" }} />
            <Text>Hello</Text>
            <Text>{"World"}</Text>
            <TextInput placeholder={"Search"} />
            <Stack screenOptions={() => ({ tabBarLabel: "Feed" })} />
            <Text testID="not-visible" style={{ fontWeight: "600" }}>{t("ok")}</Text>
            <Text> · </Text>
          </View>
        );
      }
    `;
    expect(findHardcodedStrings("sample.tsx", source)).toEqual([
      'sample.tsx:3: "Settings"',
      'sample.tsx:4: "Wrapped"',
      'sample.tsx:6: "Close"',
      'sample.tsx:7: "Home"',
      'sample.tsx:8: "Hello"',
      'sample.tsx:9: "World"',
      'sample.tsx:10: "Search"',
      'sample.tsx:11: "Feed"',
    ]);
  });

  it("ignores a title key outside navigation options", () => {
    const source = `
      const post = { id: 1, title: "Fixture post" };
      export function B() {
        return <PostCard post={{ title: "Inline fixture" }} onPress={() => ({ title: "x" })} />;
      }
    `;
    expect(findHardcodedStrings("sample.tsx", source)).toEqual([]);
  });
});
