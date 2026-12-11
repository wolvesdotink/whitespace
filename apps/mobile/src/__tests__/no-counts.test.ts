// Likes, follower counts and view counts are visible only to the account
// they belong to (docs/PLAN.md, "Likes, counts and comments"). The feed and
// the design system show content to everyone else, so none of their types
// may carry a count. If a prop or field like `likeCount` existed, someone
// would soon render it. This test makes adding one a deliberate decision.
//
// It reads every name a component or type could carry a count under: the
// properties of types, interfaces and inline object types, the names in
// destructured parameters, the attributes passed in JSX, and the keys of
// object literals, which an inferred type or a spread can turn into props. It splits
// camelCase names into words and fails on a word that names a count or an
// engagement signal. It checks names, not meaning: a count under an
// innocent name passes, so review still matters.
//
// It reads every source file of the feed, the navigation, the app's
// components and screens, and the design system's components.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import ts from "typescript";

const COUNT_WORDS = new Set([
  "count",
  "counts",
  "total",
  "like",
  "likes",
  "liked",
  "likers",
  "follower",
  "followers",
  "view",
  "views",
  "viewer",
  "viewers",
  "play",
  "plays",
  "impression",
  "impressions",
  "reach",
  "engagement",
  "popularity",
  "score",
  "trending",
  "reactions",
  "shares",
  "reposts",
]);

/** Splits `likeCount` or `view_count` into lower-case words. */
function wordsOf(name: string): string[] {
  return name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[\s_-]+/)
    .map((word) => word.toLowerCase())
    .filter((word) => word !== "");
}

type Found = { name: string; where: string };

/** Every name in a source that could carry a count, with its line. */
function namesIn(path: string, text: string): Found[] {
  const source = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found: Found[] = [];
  const add = (name: ts.Node) => {
    const { line } = source.getLineAndCharacterOfPosition(name.getStart(source));
    // A computed key in a string, `{ ["likeCount"]: 3 }`, names a property too.
    const key =
      ts.isComputedPropertyName(name) && ts.isStringLiteralLike(name.expression)
        ? name.expression.text
        : name.getText(source);
    found.push({ name: key.replace(/["'`]/g, ""), where: `${path}:${line + 1}` });
  };
  const visit = (node: ts.Node) => {
    // Fields of types, interfaces, inline object types and classes.
    if (ts.isPropertySignature(node) || ts.isPropertyDeclaration(node)) add(node.name);
    // `{ likeCount }` or `{ likes: count }` in a parameter or a variable.
    if (ts.isBindingElement(node)) {
      add(node.propertyName ?? node.name);
      if (node.propertyName !== undefined && ts.isIdentifier(node.name)) add(node.name);
    }
    // `<Card likeCount={n} />`
    if (ts.isJsxAttribute(node)) add(node.name);
    // `{ likeCount: 3 }` and `{ likes }` in an object literal. `typeof` can
    // make a props type of one, and a JSX spread passes it on.
    if (ts.isPropertyAssignment(node) || ts.isShorthandPropertyAssignment(node)) add(node.name);
    // Methods, getters and setters, in an object literal, a class or a type.
    // A spread reads `{ get likeCount() { return 3; } }` like a plain field.
    if (
      ts.isMethodDeclaration(node) ||
      ts.isMethodSignature(node) ||
      ts.isGetAccessorDeclaration(node) ||
      ts.isSetAccessorDeclaration(node)
    )
      add(node.name);
    // `props.likeCount = 3` or `props["likeCount"] = 3` adds a property.
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken) {
      const target = node.left;
      if (ts.isPropertyAccessExpression(target)) add(target.name);
      if (ts.isElementAccessExpression(target) && ts.isStringLiteralLike(target.argumentExpression))
        add(target.argumentExpression);
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found;
}

// Names that platforms define, which split into a count word by accident.
const PLATFORM_NAMES = new Set(["viewBox"]);

function countNamesIn(found: Found[]): string[] {
  return found
    .filter(({ name }) => !PLATFORM_NAMES.has(name))
    .filter(({ name }) => wordsOf(name).some((word) => COUNT_WORDS.has(word)))
    .map(({ name, where }) => `${where}: ${name}`);
}

/** Every .ts and .tsx file under a directory, outside tests. */
function sourcesUnder(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) return entry === "__tests__" ? [] : sourcesUnder(path);
    return /\.tsx?$/.test(entry) && !/\.test\.tsx?$/.test(entry) ? [path] : [];
  });
}

const src = join(__dirname, "..");
const DIRECTORIES = [
  join(src, "feed"),
  join(src, "navigation"),
  join(src, "components"),
  join(src, "app"),
  join(src, "../../../packages/ui/src/components"),
];
const FILES = DIRECTORIES.flatMap(sourcesUnder);
const root = join(src, "../../..");
const scan = (paths: string[]) =>
  countNamesIn(paths.flatMap((path) => namesIn(relative(root, path), readFileSync(path, "utf8"))));

describe("no counts in feed types or component props", () => {
  it("reads the feed, navigation, screens and every design system component", () => {
    const read = FILES.map((path) => relative(root, path));
    for (const file of [
      "apps/mobile/src/feed/types.ts",
      "apps/mobile/src/feed/FeedItemView.tsx",
      "apps/mobile/src/feed/Feed.tsx",
      "apps/mobile/src/navigation/AppTabBar.tsx",
      "apps/mobile/src/components/NotBuiltScreen.tsx",
      "apps/mobile/src/app/(tabs)/index.tsx",
      "packages/ui/src/components/MediaCard.tsx",
      "packages/ui/src/components/TabBar.tsx",
    ]) {
      expect(read).toContain(file);
    }
    const types = FILES.find((path) => path.endsWith("feed/types.ts")) as string;
    expect(namesIn(types, readFileSync(types, "utf8")).map((p) => p.name)).toContain(
      "dominantColor",
    );
  });

  it("finds no name like a count", () => {
    expect(scan(FILES)).toEqual([]);
  });

  // Negative controls: the real scanner on small sources that are not files.
  it.each([
    ["a type", "type Props = { likeCount: number };", "likeCount"],
    ["an interface", "interface Props { followers: number }", "followers"],
    [
      "an inline props object",
      "export function Card(props: { viewCount: number }) { return null; }",
      "viewCount",
    ],
    [
      "a destructured parameter",
      "export function Card({ likes }: Props) { return likes; }",
      "likes",
    ],
    [
      "a renamed destructured parameter",
      "export function Card({ total: shown }: Props) { return shown; }",
      "total",
    ],
    ["a JSX attribute", "const card = <MediaCard play_count={3} />;", "play_count"],
    ["a quoted property", 'type Props = { "view-count": number };', "view-count"],
    [
      "an inferred props type passed through a spread",
      "const props = { likeCount: 3 };\ntype Props = typeof props;\nconst card = <Card {...props} />;",
      "likeCount",
    ],
    [
      "a shorthand property",
      "const followers = 3;\nconst card = <Card {...{ followers }} />;",
      "followers",
    ],
    [
      "an object literal passed as a prop value",
      "const card = <Card stats={{ viewCount: 3 }} />;",
      "viewCount",
    ],
    ["a computed string key", 'const props = { ["play_count"]: 3 };', "play_count"],
    ["a computed template key", "const props = { [`totalPlays`]: 3 };", "totalPlays"],
    ["a property set by assignment", "props.likes = 3;", "likes"],
    ["a property set by a string index", 'props["reposts"] = 3;', "reposts"],
    ["a method in an object literal", "const card = { score() { return 3; } };", "score"],
    [
      "a getter passed through a spread",
      "const props = { get likeCount() { return 3; } };\nconst card = <Card {...props} />;",
      "likeCount",
    ],
    [
      "a setter in an object literal",
      "const props = { set reposts(value: number) {} };",
      "reposts",
    ],
    ["a getter in a class", "class Model { get followers() { return 3; } }", "followers"],
    ["a method in an interface", "interface Props { views(): number }", "views"],
  ])("catches a count in %s", (_, source, name) => {
    const found = countNamesIn(namesIn("fixture.tsx", source));
    expect(found.map((entry) => entry.replace(/:\d+:/, ":"))).toEqual([`fixture.tsx: ${name}`]);
  });

  it("lets through the platform names it lists, and only those", () => {
    expect(countNamesIn(namesIn("fixture.tsx", '<Svg viewBox="0 0 24 24" />'))).toEqual([]);
    expect(countNamesIn(namesIn("fixture.tsx", "<Svg viewCount={1} />"))).toEqual([
      "fixture.tsx:1: viewCount",
    ]);
  });

  it("passes names that only contain the letters of a count word", () => {
    const source = `
      type Props = { viewport: number; preview: string; account: string; overview: string };
      interface More { accountId: string; display: string; replay: boolean; plain: string }
      export function Card({ viewport, preview, account }: Props) {
        const style = { overview: 1, replay: true, ["display"]: "flex" };
        style.plain = preview;
        return <MediaCard discount={0} likelihood={viewport} {...{ account }} style={style} />;
      }
    `;
    expect(countNamesIn(namesIn("fixture.tsx", source))).toEqual([]);
  });

  it("catches the names it claims to catch", () => {
    const words = [
      "likes",
      "likeCount",
      "followers",
      "followerCount",
      "views",
      "view_count",
      "totalPlays",
    ];
    for (const name of words) {
      expect({ name, flagged: wordsOf(name).some((w) => COUNT_WORDS.has(w)) }).toEqual({
        name,
        flagged: true,
      });
    }
    for (const name of ["preview", "overview", "dominantColor", "label", "opened", "accountId"]) {
      expect({ name, flagged: wordsOf(name).some((w) => COUNT_WORDS.has(w)) }).toEqual({
        name,
        flagged: false,
      });
    }
  });
});
