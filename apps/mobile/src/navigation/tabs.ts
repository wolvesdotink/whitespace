import type { MessageId } from "@whitespace/i18n";
import type { IconName } from "@whitespace/ui";

/**
 * The five destinations of the tab bar, in reading order. `name` is the
 * route file in `app/(tabs)`. Create sits in the centre as the primary
 * action.
 */
export const TABS = [
  { name: "index", label: "tabs.home", icon: "home" },
  { name: "explore", label: "tabs.explore", icon: "compass" },
  { name: "create", label: "tabs.create", icon: "add", primary: true },
  { name: "messages", label: "tabs.messages", icon: "message" },
  { name: "profile", label: "tabs.profile", icon: "user" },
] as const satisfies readonly {
  name: string;
  label: MessageId;
  icon: IconName;
  primary?: boolean;
}[];

export type TabName = (typeof TABS)[number]["name"];

/** The id of a tab on the web. Its panel names it in `aria-labelledby`. */
export const tabIdOf = (name: string) => `tab-${name}`;

/** The id of a tab's panel on the web. Its tab names it in `aria-controls`. */
export const panelIdOf = (name: string) => `tabpanel-${name}`;
