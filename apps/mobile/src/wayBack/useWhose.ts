import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";

/** Names an account in a sentence. One without a profile has no handle. */
export function useWhose(): (handle: string | null | undefined) => string {
  const intl = useIntl();
  return (handle) =>
    handle ? isolate(`@${handle}`) : intl.formatMessage({ id: "wayBack.unnamed" });
}
