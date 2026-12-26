import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { screen } from "@testing-library/react-native";
import { LOGO_ASPECT, LOGO_PATH, LOGO_VIEWBOX, Logo } from "../Logo";
import { renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";

const svg = readFileSync(join(__dirname, "../../../../assets/logo.svg"), "utf8");

/**
 * The SHA-256 digest of the `d` attribute of the logo as the designer
 * supplied it. The checks below compare the copies with each other, and this
 * one ties them to the supplied drawing, so a new path in every copy fails.
 * Change it only for a new logo, with the digest of its supplied path.
 */
const SUPPLIED_PATH_SHA256 = "bbe6ddb7a7f86fda5e2211e177d1db4c1b4090123636e232507c84abb0ea7996";

describe("assets/logo.svg", () => {
  it("draws the path that was supplied", () => {
    expect(createHash("sha256").update(LOGO_PATH, "utf8").digest("hex")).toBe(SUPPLIED_PATH_SHA256);
  });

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

  it("keeps the aspect ratio at the width it is given", async () => {
    const width = 44;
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
