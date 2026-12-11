import { readFileSync } from "node:fs";
import { join } from "node:path";
import { screen } from "@testing-library/react-native";
import { LOGO_ASPECT, LOGO_PATH, LOGO_VIEWBOX, Logo } from "../Logo";
import { renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";

const svg = readFileSync(join(__dirname, "../../../../assets/logo.svg"), "utf8");

describe("assets/logo.svg", () => {
  it("draws the same single path as the component and app icon", () => {
    const icon = readFileSync(join(__dirname, "../../../../assets/icon.svg"), "utf8");
    for (const asset of [svg, icon]) {
      expect([...asset.matchAll(/<path[^>]* d="([^"]+)"/g)].map((m) => m[1])).toEqual([LOGO_PATH]);
    }
    expect(svg).toContain(`viewBox="${LOGO_VIEWBOX}"`);
  });

  it("fills with currentColor without strokes", () => {
    expect(svg).toContain('fill="currentColor"');
    expect(svg).not.toMatch(/stroke|<circle|<g |id=|<title|<desc|<!--/);
  });

  it("has none of the animation leftovers of the export", () => {
    expect(svg).not.toMatch(/dash|class=|style=|data-|transform/);
  });
});

describe("Logo", () => {
  it("takes its aspect ratio from the view box", () => {
    const [, , width, height] = LOGO_VIEWBOX.split(" ").map(Number);
    expect(LOGO_ASPECT).toBe((height ?? 0) / (width ?? 1));
  });

  it.each([24, 44, 200])("keeps the aspect ratio at %d pt wide", async (width) => {
    await renderWithTheme(<Logo width={width} label="Whitespace" />);
    const mark = screen.getByRole("img", { name: "Whitespace" });
    expect(mark).toHaveStyle({ width, height: width * LOGO_ASPECT });
    expect(JSON.stringify(mark.children)).toContain(LOGO_PATH);
  });

  it("is hidden from screen readers without a label", async () => {
    await renderWithTheme(<Logo width={48} />);
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("takes a colour token that overrides the surface", async () => {
    await renderWithTheme(<Logo width={48} label="Whitespace" color="onScrimLight" />, {
      scheme: "dark",
    });
    const svgView = screen.getByRole("img", { name: "Whitespace" }).children[0];
    expect(svgView).toHaveProp("fill", palettes.dark.onScrimLight);
  });
});
