// Turns the coolicons SVG files in ICON_LIST into react-native-svg components.
// This module only computes file contents. generate-icons.ts writes them, and
// the drift test compares them with the files that are checked in.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ICON_LIST, ICON_STYLES, type IconStyle } from "../src/icons/icon-list.ts";

/** SVG elements coolicons may use, with their react-native-svg component. */
const ELEMENTS: Record<string, string> = {
  circle: "Circle",
  ellipse: "Ellipse",
  line: "Line",
  path: "Path",
  polygon: "Polygon",
  polyline: "Polyline",
  rect: "Rect",
};

/** Attributes whose value react-native-svg takes as a number. */
const NUMERIC = new Set(["strokeWidth", "opacity", "strokeOpacity", "fillOpacity"]);

type Attributes = [name: string, value: string][];
type Element = { tag: string; attributes: Attributes };

const camelCase = (name: string) => name.replace(/-([a-z])/g, (_, c: string) => c.toUpperCase());
const pascalCase = (name: string) =>
  name.replace(/(^|-)([a-z0-9])/g, (_, __, c: string) => c.toUpperCase());

function parseAttributes(source: string): Attributes {
  const attributes: Attributes = [];
  const rest = source.replace(/\s*([a-zA-Z-:]+)="([^"]*)"/g, (_, name: string, value: string) => {
    attributes.push([name, value]);
    return "";
  });
  if (rest.trim() !== "") throw new Error(`Cannot read attributes: ${source}`);
  return attributes;
}

/**
 * Reads one coolicons file. It accepts only the shape coolicons uses: a 24 by
 * 24 root with self-closing shape elements inside. Anything else is an error,
 * so a change in the source shows up here and not as a broken icon.
 */
export function parseSvg(svg: string, file: string): Element[] {
  const root = /^\s*<svg([^>]*)>([\s\S]*)<\/svg>\s*$/.exec(svg);
  if (!root) throw new Error(`${file}: not a single <svg> element`);
  const viewBox = parseAttributes(root[1] ?? "").find(([name]) => name === "viewBox")?.[1];
  if (viewBox !== "0 0 24 24") {
    throw new Error(`${file}: expected viewBox "0 0 24 24"`);
  }
  const elements: Element[] = [];
  const rest = (root[2] ?? "").replace(/<([a-z]+)([^>]*?)\/>/g, (_, tag: string, attrs: string) => {
    if (!(tag in ELEMENTS)) throw new Error(`${file}: unsupported element <${tag}>`);
    elements.push({ tag, attributes: parseAttributes(attrs) });
    return "";
  });
  if (rest.trim() !== "") throw new Error(`${file}: unexpected content ${rest.trim()}`);
  if (elements.length === 0) throw new Error(`${file}: no shapes`);
  return elements;
}

function renderAttribute([name, value]: [string, string]): string {
  const prop = camelCase(name);
  if (NUMERIC.has(prop) && /^-?\d+(\.\d+)?$/.test(value)) return `${prop}={${value}}`;
  return `${prop}=${JSON.stringify(value)}`;
}

function renderElement({ tag, attributes }: Element): string {
  const props = attributes.map((a) => `        ${renderAttribute(a)}`).join("\n");
  return `      <${ELEMENTS[tag]}\n${props}\n      />`;
}

export const componentName = (name: string, style: IconStyle) =>
  `${pascalCase(name)}${pascalCase(style)}`;

function renderIcon(name: string, source: string, sourceDir: string, version: string): string {
  const parts: string[] = [];
  const used = new Set<string>();
  for (const [style, folder] of Object.entries(ICON_STYLES) as [IconStyle, string][]) {
    const file = `${folder}/${source}.svg`;
    const elements = parseSvg(readFileSync(join(sourceDir, file), "utf8"), file);
    for (const element of elements) used.add(ELEMENTS[element.tag] as string);
    parts.push(
      [
        `/** coolicons \`${source}\`, ${pascalCase(style)} style, Round corners. */`,
        `export function ${componentName(name, style)}(props: SvgProps) {`,
        "  return (",
        '    <Svg viewBox="0 0 24 24" fill="none" {...props}>',
        ...elements.map(renderElement),
        "    </Svg>",
        "  );",
        "}",
      ].join("\n"),
    );
  }
  const imports = [...used].sort().join(", ");
  return [
    header(version),
    `import Svg, { ${imports}, type SvgProps } from "react-native-svg";`,
    "",
    parts.join("\n\n"),
    "",
  ].join("\n");
}

function header(version: string): string {
  return [
    `// Generated from @coolicons/svg ${version} by packages/ui/scripts/generate-icons.ts.`,
    "// Do not edit. Change src/icons/icon-list.ts and run `pnpm --filter @whitespace/ui icons`.",
    "// coolicons is MIT licensed. See LICENSE in this folder.",
    "",
  ].join("\n");
}

function renderIndex(version: string): string {
  const names = Object.keys(ICON_LIST).sort();
  const imports = names.map(
    (name) =>
      `import { ${componentName(name, "fill")}, ${componentName(name, "line")} } from "./${name}";`,
  );
  const entries = names.map(
    (name) =>
      `  ${name}: { line: ${componentName(name, "line")}, fill: ${componentName(name, "fill")} },`,
  );
  return [
    header(version),
    ...imports,
    "",
    "/** Every generated icon by name, in Line and Fill style. */",
    "export const GLYPHS = {",
    ...entries,
    "} as const;",
    "",
  ].join("\n");
}

/**
 * Returns every file the generator writes into src/icons/generated, by file
 * name. `sourceDir` is the root of the `@coolicons/svg` package.
 */
export function renderIconFiles(sourceDir: string): Record<string, string> {
  const pkg = JSON.parse(readFileSync(join(sourceDir, "package.json"), "utf8")) as {
    version: string;
  };
  return {
    ...Object.fromEntries(
      Object.entries(ICON_LIST).map(([name, { source }]) => [
        `${name}.tsx`,
        renderIcon(name, source, sourceDir, pkg.version),
      ]),
    ),
    "index.ts": renderIndex(pkg.version),
    LICENSE: readFileSync(join(sourceDir, "LICENSE"), "utf8"),
  };
}
