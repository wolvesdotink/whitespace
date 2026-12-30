// The native splash and the web launch layer are static files that cannot
// import tokens, so this keeps them in step with the opening.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { logoSize, palettes } from "@whitespace/ui";

const root = join(__dirname, "..", "..");
const read = (file: string) => readFileSync(join(root, file), "utf8");
const lower = (colour: string) => colour.toLowerCase();

// The frame and the ring are the same in both themes.
const frame = lower(palettes.dark.launch);
const onFrame = lower(palettes.dark.onLaunch);

it("uses one launch colour in both themes", () => {
  expect(lower(palettes.light.launch)).toBe(frame);
  expect(lower(palettes.light.onLaunch)).toBe(onFrame);
});

it("gives the native splash the frame colour and the mark width", () => {
  const { expo } = JSON.parse(read("app.json"));
  expect(lower(expo.backgroundColor)).toBe(frame);
  const splash = expo.plugins.find(
    (plugin: unknown) => Array.isArray(plugin) && plugin[0] === "expo-splash-screen",
  );
  expect(splash).toBeDefined();
  expect(lower(splash[1].backgroundColor)).toBe(frame);
  expect(splash[1].imageWidth).toBe(logoSize.opening);
});

it("gives the web launch layer the frame colour and the mark width", () => {
  const html = read("public/index.html");
  expect(lower(html.match(/name="theme-color" content="([^"]+)"/)?.[1] ?? "")).toBe(frame);
  expect(lower(html.match(/body \{[^}]*background: ([^;]+);/)?.[1] ?? "")).toBe(frame);
  const launch = html.match(/#launch \{[^}]*background: (#[0-9a-fA-F]{6}) [^;]*\/ (\d+)px/);
  expect(launch).not.toBeNull();
  expect(lower(launch?.[1] ?? "")).toBe(frame);
  expect(Number(launch?.[2])).toBe(logoSize.opening);
});

it("gives the home screen a manifest in the frame colour, with icons of the sizes it names", () => {
  const html = read("public/index.html");
  const linked = (rel: string) => html.match(`rel="${rel}" href="/([^"]+)"`)?.[1] ?? "";
  const manifest = JSON.parse(read(`public/${linked("manifest")}`));
  expect(lower(manifest.theme_color)).toBe(frame);
  expect(lower(manifest.background_color)).toBe(frame);
  const icons = [...manifest.icons, { src: `/${linked("apple-touch-icon")}`, sizes: "180x180" }];
  for (const { src, sizes } of icons) {
    // A PNG states its width and height in bytes 16 to 23.
    const png = readFileSync(join(root, "public", src));
    expect([src, `${png.readUInt32BE(16)}x${png.readUInt32BE(20)}`]).toEqual([src, sizes]);
  }
});

it("hides the launch layer and shows the fallback text in the ring colour when scripts are off", () => {
  const html = read("public/index.html");
  const noscript = html.match(/<noscript>\s*<style>([\s\S]*?)<\/style>/)?.[1] ?? "";
  expect(noscript).toMatch(/#launch \{ display: none; \}/);
  expect(lower(noscript.match(/body \{ color: ([^;]+);/)?.[1] ?? "")).toBe(onFrame);
  // The notice itself, in the body, so a visitor without scripts gets an answer.
  const body = html.slice(html.indexOf("<body>"));
  expect(body).toMatch(/<noscript>[^<]*JavaScript[^<]*<\/noscript>/);
});
