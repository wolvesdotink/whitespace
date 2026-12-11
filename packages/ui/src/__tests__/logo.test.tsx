import { readFileSync } from "node:fs";
import { join } from "node:path";
import { screen } from "@testing-library/react-native";
import { LOGO_SHAPES, LOGO_VIEWBOX, Logo } from "../Logo";
import { renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";

const svg = readFileSync(join(__dirname, "../../../../assets/logo.svg"), "utf8");

describe("assets/logo.svg", () => {
  it("draws the same shapes as the Logo component", () => {
    const paths = [...svg.matchAll(/<path[^>]* d="([^"]+)"/g)].map((m) => m[1]);
    expect(paths).toEqual([...LOGO_SHAPES.rings]);
    const { cx, cy, r } = LOGO_SHAPES.planet;
    expect(svg).toContain(`<circle cx="${cx}" cy="${cy}" r="${r}"`);
    expect(svg).toContain(`viewBox="0 0 ${LOGO_VIEWBOX} ${LOGO_VIEWBOX}"`);
  });

  it("strokes in currentColor at 2 px whatever its size", () => {
    expect(svg).toContain('stroke="currentColor"');
    expect(svg).toContain('stroke-width="2"');
    const shapes = svg.match(/<(path|circle)\b/g) ?? [];
    const fixed = svg.match(/vector-effect="non-scaling-stroke"/g) ?? [];
    expect(fixed).toHaveLength(shapes.length);
  });

  it("has none of the animation leftovers of the export", () => {
    expect(svg).not.toMatch(/dash|class=|style=|data-|transform/);
  });
});

describe("Logo", () => {
  it.each([24, 48, 200])("keeps a 2 pt stroke at %d pt", async (size) => {
    await renderWithTheme(<Logo size={size} label="Whitespace" />);
    const svgView = screen.getByRole("img", { name: "Whitespace" }).children[0];
    // The mark is drawn on a 400 unit grid and scaled to `size`.
    const units = (2 * LOGO_VIEWBOX) / size;
    expect(svgView).toHaveProp("strokeWidth", units);
  });

  it("is hidden from screen readers without a label", async () => {
    await renderWithTheme(<Logo size={48} />);
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("takes a colour token that overrides the surface", async () => {
    await renderWithTheme(<Logo size={48} label="Whitespace" color="onScrimLight" />, {
      scheme: "dark",
    });
    const svgView = screen.getByRole("img", { name: "Whitespace" }).children[0];
    expect(svgView).toHaveProp("stroke", palettes.dark.onScrimLight);
  });
});
