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
