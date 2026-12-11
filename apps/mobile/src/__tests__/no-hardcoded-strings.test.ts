// Guards against user-facing text written straight into components. Every
// string a user sees must come from the translation layer.
//
// The check parses each .tsx file under src/ (tests excluded) and reports:
// - text between JSX tags, such as <Text>Hello</Text>
// - string literals as JSX children, such as <Text>{"Hello"}</Text>
// - string literals in props that users see or hear, such as accessibilityLabel
// - string literals in screen options that users see, such as title
//
// Limits: it does not follow values through variables, constants, function
// calls or template literals with placeholders, and it does not read .ts files.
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

const hasLetter = (text: string) => /\p{L}/u.test(text);

function isStringLiteral(
  node: ts.Node,
): node is ts.StringLiteral | ts.NoSubstitutionTemplateLiteral {
  return ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node);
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
  const root = join(__dirname, "..");

  it("finds none in the app's components", () => {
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
        return (
          <View accessibilityLabel="Close">
            <Stack.Screen options={{ title: "Home" }} />
            <Text>Hello</Text>
            <Text>{"World"}</Text>
            <TextInput placeholder={"Search"} />
            <Text testID="not-visible" style={{ fontWeight: "600" }}>{t("ok")}</Text>
            <Text> · </Text>
          </View>
        );
      }
    `;
    expect(findHardcodedStrings("sample.tsx", source)).toEqual([
      'sample.tsx:4: "Close"',
      'sample.tsx:5: "Home"',
      'sample.tsx:6: "Hello"',
      'sample.tsx:7: "World"',
      'sample.tsx:8: "Search"',
    ]);
  });
});
