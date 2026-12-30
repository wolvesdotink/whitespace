import type { MessageId } from "@whitespace/i18n";
import type { IconName } from "@whitespace/ui";

/**
 * The destinations of the tab bar, in reading order. `name` is the route
 * file in `app/(tabs)`.
 */
export const TABS = [
  { name: "index", label: "tabs.home", icon: "home" },
  { name: "explore", label: "tabs.explore", icon: "compass" },
  { name: "profile", label: "tabs.profile", icon: "user" },
  { name: "create", label: "tabs.create", icon: "create", apart: true },
] as const satisfies readonly {
  name: string;
  label: MessageId;
  icon: IconName;
  /** Stands in a round piece of its own, since it makes something and shows nothing. */
  apart?: true;
}[];

export type TabName = (typeof TABS)[number]["name"];

/** The id of a tab on the web. Its panel names it in `aria-labelledby`. */
export const tabIdOf = (name: string) => `tab-${name}`;

/** The id of a tab's panel on the web. Its tab names it in `aria-controls`. */
export const panelIdOf = (name: string) => `tabpanel-${name}`;
