import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { screen } from "@testing-library/react-native";
import { renderIconFiles } from "../../scripts/icons.ts";
import { GLYPHS } from "../icons/generated";
import { Icon } from "../icons/Icon";
import { ICON_LIST, type IconName } from "../icons/icon-list";
import { renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";

const names = Object.keys(ICON_LIST) as IconName[];
const generatedDir = join(__dirname, "../icons/generated");
const coolicons = dirname(require.resolve("@coolicons/svg/package.json"));

describe("generated icons", () => {
  it("cover the icons the first screens need", () => {
    expect(names).toEqual(
      expect.arrayContaining([
        "home",
        "search",
        "add",
        "message",
        "user",
        "heart",
        "bookmark",
        "settings",
        "close",
        "more",
        "back",
        "forward",
      ]),
    );
  });

  it.each(names)("%s exists in Line and Fill style", (name) => {
    expect(typeof GLYPHS[name].line).toBe("function");
    expect(typeof GLYPHS[name].fill).toBe("function");
  });

  it("has no icon that is not in the list", () => {
    expect(Object.keys(GLYPHS).sort()).toEqual([...names].sort());
  });

  it("match what the generator writes from @coolicons/svg", () => {
    const expected = renderIconFiles(coolicons);
    const actual = Object.fromEntries(
      readdirSync(generatedDir).map((file) => [
        file,
        readFileSync(join(generatedDir, file), "utf8"),
      ]),
    );
    // Compare file by file, so a failure names the file that drifted.
    expect(Object.keys(actual).sort()).toEqual(Object.keys(expected).sort());
    for (const [file, content] of Object.entries(expected)) {
      expect({ file, content: actual[file] }).toEqual({ file, content });
    }
  });

  it("ship the coolicons licence next to the generated files", () => {
    const licence = readFileSync(join(generatedDir, "LICENSE"), "utf8");
    expect(licence).toMatch(/^MIT License/);
    expect(licence).toContain("Permission is hereby granted, free of charge");
  });

  it("draw with currentColor, so the colour prop reaches every stroke and fill", () => {
    for (const name of names) {
      const source = readFileSync(join(generatedDir, `${name}.tsx`), "utf8");
      const colours = [...source.matchAll(/(?:stroke|fill)="([^"]+)"/g)].map((m) => m[1]);
      expect(colours.filter((c) => c !== "none" && c !== "currentColor")).toEqual([]);
    }
  });
});

describe("Icon", () => {
  it("is hidden from screen readers when decorative", async () => {
    await renderWithTheme(<Icon name="heart" decorative testID="icon" />);
    const icon = screen.getByTestId("icon", { includeHiddenElements: true });
    expect(icon).toHaveProp("accessible", false);
    expect(icon).toHaveProp("aria-hidden", true);
    expect(icon).toHaveProp("importantForAccessibility", "no-hide-descendants");
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("is an image with the given name when labelled", async () => {
    await renderWithTheme(<Icon name="heart" label="Liked" testID="icon" />);
    expect(screen.getByRole("img", { name: "Liked" })).toBe(
      screen.getByTestId("icon", { includeHiddenElements: true }),
    );
    expect(screen.getByTestId("icon", { includeHiddenElements: true })).not.toHaveProp(
      "aria-hidden",
      true,
    );
  });

  it("demands a label or the decorative flag, and not both", () => {
    // These lines only have to fail to compile. typecheck runs them.
    const typeChecks = () => [
      // @ts-expect-error An icon needs a label or the decorative flag.
      <Icon key="none" name="heart" />,
      // @ts-expect-error An icon cannot be decorative and labelled.
      <Icon key="both" name="heart" label="Liked" decorative />,
    ];
    expect(typeChecks).toBeDefined();
  });

  it("draws the filled style when active", async () => {
    await renderWithTheme(<Icon name="heart" decorative testID="icon" />);
    const line = JSON.stringify(screen.toJSON());
    await renderWithTheme(<Icon name="heart" active decorative testID="icon" />);
    const fill = JSON.stringify(screen.toJSON());
    expect(fill).not.toEqual(line);
  });

  it("takes a colour token that overrides the surface", async () => {
    await renderWithTheme(<Icon name="heart" color="onScrimLight" decorative testID="icon" />, {
      scheme: "dark",
    });
    const svg = screen.getByTestId("icon", { includeHiddenElements: true }).children[0];
    expect(svg).toHaveProp("color", palettes.dark.onScrimLight);
  });

  const mirrored = names.filter((name) => "mirrorInRtl" in ICON_LIST[name]);

  it("mirrors back and forward, and nothing else", () => {
    expect(mirrored.sort()).toEqual(["back", "forward"]);
  });

  it.each(["back", "forward", "heart"] as const)(
    "%s mirrors in right to left only if it points",
    async (name) => {
      await renderWithTheme(<Icon name={name} decorative testID="icon" />, { direction: "ltr" });
      expect(screen.getByTestId("icon", { includeHiddenElements: true })).not.toHaveStyle({
        transform: [{ scaleX: -1 }],
      });

      await renderWithTheme(<Icon name={name} decorative testID="icon" />, { direction: "rtl" });
      const icon = screen.getByTestId("icon", { includeHiddenElements: true });
      if (mirrored.includes(name)) {
        expect(icon).toHaveStyle({ transform: [{ scaleX: -1 }] });
      } else {
        expect(icon).not.toHaveStyle({ transform: [{ scaleX: -1 }] });
      }
    },
  );
});
