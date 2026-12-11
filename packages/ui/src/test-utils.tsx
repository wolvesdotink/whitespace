// Helpers for the tests of this package. Not exported from the package.

import { render } from "@testing-library/react-native";
import type { ReactElement } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { type Direction, ThemeProvider } from "./theme/ThemeProvider";
import type { ColorScheme } from "./tokens/colors";

export type RenderSetup = { scheme?: ColorScheme; direction?: Direction };

/** Every combination of colour scheme and direction, for `describe.each`. */
export const SETUPS: Required<RenderSetup>[] = [
  { scheme: "light", direction: "ltr" },
  { scheme: "dark", direction: "ltr" },
  { scheme: "light", direction: "rtl" },
  { scheme: "dark", direction: "rtl" },
];

/** A phone with a notch and a home indicator, 360 pt wide. */
export const PHONE_METRICS = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

export function renderWithTheme(ui: ReactElement, { scheme, direction }: RenderSetup = {}) {
  return render(
    <SafeAreaProvider initialMetrics={PHONE_METRICS}>
      <ThemeProvider
        {...(scheme !== undefined && { scheme })}
        {...(direction !== undefined && { direction })}
      >
        {ui}
      </ThemeProvider>
    </SafeAreaProvider>,
  );
}

type JsonNode =
  | {
      type: string;
      props: { style?: unknown; allowFontScaling?: unknown; [prop: string]: unknown };
      children: JsonNode[] | null;
    }
  | string;

function flatStyle(style: unknown): Record<string, unknown> {
  if (Array.isArray(style)) return Object.assign({}, ...style.map(flatStyle));
  if (style && typeof style === "object") return style as Record<string, unknown>;
  return {};
}

const TEXT_LIMITS = ["numberOfLines", "maxFontSizeMultiplier", "adjustsFontSizeToFit"] as const;
const BOX_LIMITS = ["height", "maxHeight"] as const;

/**
 * Lists props and styles in a rendered tree that would cut text off when it
 * grows: a line limit, a cap on font scaling, or a fixed size on a box that
 * holds text. A width limit is not a risk: text wraps and the box grows
 * downwards. Jest does not lay out, so this reads props and cannot see
 * overflow that layout alone causes.
 */
export function findClippingRisks(tree: unknown): string[] {
  const risks: string[] = [];
  const containsText = (node: JsonNode): boolean =>
    typeof node === "string" ||
    node.type === "Text" ||
    (node.children ?? []).some((child) => containsText(child));

  const visit = (node: JsonNode, path: string) => {
    if (typeof node === "string") return;
    const here = `${path}/${node.type}`;
    const style: { overflow?: unknown; [key: string]: unknown } = flatStyle(node.props.style);
    if (node.type === "Text") {
      for (const prop of TEXT_LIMITS) {
        if (node.props[prop] !== undefined) risks.push(`${here}: ${prop}`);
      }
      if (node.props.allowFontScaling === false) risks.push(`${here}: allowFontScaling=false`);
    }
    if (containsText(node)) {
      for (const key of BOX_LIMITS) {
        if (style[key] !== undefined) risks.push(`${here}: ${key}=${String(style[key])}`);
      }
      if (node.type !== "Text" && style.overflow === "hidden") {
        risks.push(`${here}: overflow=hidden`);
      }
    }
    for (const child of node.children ?? []) visit(child, here);
  };
  const roots = (Array.isArray(tree) ? tree : [tree]) as (JsonNode | null)[];
  for (const root of roots) if (root) visit(root, "");
  return risks;
}
