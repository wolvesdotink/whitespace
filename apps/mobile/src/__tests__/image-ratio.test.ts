// The frame of an image is the aspect ratio its author signed. The app
// reads the code with a table of its own, so a test holds the table to
// the protocol's `AspectRatio` in `crates/ws-protocol`.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ratioOf } from "../session/controller";

const SOURCE = readFileSync(
  join(__dirname, "../../../../crates/ws-protocol/src/post/block.rs"),
  "utf8",
);

/** The arms `<pattern> => <value>,` of the `match` in the Rust function `name`. */
function arms(name: string, pattern: string, value: string): [string, string][] {
  const start = SOURCE.indexOf(`pub const fn ${name}(`);
  const body = SOURCE.slice(start, SOURCE.indexOf("\n    }\n", start));
  const arm = new RegExp(`(${pattern}) => (${value}),`, "g");
  return [...body.matchAll(arm)].map((match) => [match[1] ?? "", match[2] ?? ""]);
}

it("gives the ratio the protocol states for each of the six codes", () => {
  const variants = new Map(arms("from_code", "\\d+", "Self::\\w+"));
  const ratios = new Map(arms("ratio", "Self::\\w+", "\\(\\d+, \\d+\\)"));
  const fromSource = [...variants].map(([code, variant]) => {
    const [width, height] = (ratios.get(variant) ?? "").match(/\d+/g)?.map(Number) ?? [];
    return [Number(code), (width ?? Number.NaN) / (height ?? Number.NaN)];
  });
  expect(fromSource).toEqual([
    [1, 1],
    [2, 4 / 5],
    [3, 3 / 4],
    [4, 9 / 16],
    [5, 4 / 3],
    [6, 16 / 9],
  ]);
  expect(fromSource.map(([code]) => [code, ratioOf(code ?? 0)])).toEqual(fromSource);
});

it("refuses a code the protocol does not know", () => {
  expect(() => ratioOf(7)).toThrow();
  expect(() => ratioOf(0)).toThrow();
});
