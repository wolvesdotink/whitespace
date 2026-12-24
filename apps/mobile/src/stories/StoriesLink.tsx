import { PillButton } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Role } from "../organisations/api";
import { storiesHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { useHasStories } from "./useStories";

/**
 * The way to an account's stories in a page header: shown only while the
 * account has a live story that verified. It carries no number and no
 * other mark. `role` is the account's in the organisation whose stories they are.
 */
export function StoriesLink({
  api,
  account,
  role = null,
}: {
  api: AccountApi;
  account: string;
  role?: Role | null;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  if (!useHasStories(api, account)) return null;
  return (
    <PillButton
      {...linkTo(storiesHref(account, role))}
      label={intl.formatMessage({ id: "stories.open" })}
      testID="stories-link"
    />
  );
}
