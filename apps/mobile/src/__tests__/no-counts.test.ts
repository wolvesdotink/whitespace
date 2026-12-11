// Likes, follower counts and view counts are visible only to the account
// they belong to (docs/PLAN.md, "Likes, counts and comments"). The feed and
// the design system show content to everyone else, so none of their types
// may carry a count. If a prop or field like `likeCount` existed, someone
// would soon render it. This test makes adding one a deliberate decision.
//
// It reads every property name declared in the feed item types and in the
// props of the design system's components, splits camelCase names into
// words, and fails on a word that names a count or an engagement signal.
// It checks names, not meaning: a count under an innocent name passes, so
// review still matters.

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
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

/** Every property name declared in a type in a file, with its line. */
function propertyNames(path: string): { name: string; where: string }[] {
  const source = ts.createSourceFile(
    path,
    readFileSync(path, "utf8"),
    ts.ScriptTarget.Latest,
    true,
  );
  const found: { name: string; where: string }[] = [];
  const visit = (node: ts.Node) => {
    if ((ts.isPropertySignature(node) || ts.isPropertyDeclaration(node)) && node.name) {
      const { line } = source.getLineAndCharacterOfPosition(node.getStart(source));
      found.push({ name: node.name.getText(source), where: `${path}:${line + 1}` });
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found;
}

function countNames(paths: string[]) {
  return paths
    .flatMap(propertyNames)
    .filter(({ name }) => wordsOf(name.replace(/["']/g, "")).some((word) => COUNT_WORDS.has(word)))
    .map(({ name, where }) => `${where}: ${name}`);
}

const ui = join(__dirname, "../../../../packages/ui/src/components");
const FILES = [
  join(__dirname, "../feed/types.ts"),
  ...readdirSync(ui)
    .filter((file) => file.endsWith(".tsx"))
    .map((file) => join(ui, file)),
];

describe("no counts in feed types or component props", () => {
  it("reads the feed types and every design system component", () => {
    expect(FILES.length).toBeGreaterThan(10);
    expect(propertyNames(FILES[0] as string).map((p) => p.name)).toContain("dominantColor");
  });

  it("finds no property named like a count", () => {
    expect(countNames(FILES)).toEqual([]);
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
