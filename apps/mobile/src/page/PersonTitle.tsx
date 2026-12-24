import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";

/**
 * What a person says they are, in a sentence that says it is their own word:
 * nobody checked it, so it must not read as the word of the hub or of the
 * organisation whose page it stands on.
 */
export function PersonTitle({ title }: { title: string | null | undefined }) {
  const intl = useIntl();
  if (title == null) return null;
  return (
    <Text tone="muted">{intl.formatMessage({ id: "title.says" }, { title: isolate(title) })}</Text>
  );
}
