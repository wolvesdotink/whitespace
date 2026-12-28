import { Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Organisation } from "../organisations/api";
import { organisationDecisionsHref } from "../organisations/routes";
import type { AccountApi } from "../session/controller";
import { useHeld } from "./useHeld";

/** Says that something of this account, or of `organisation`, waits for a person's check, and leads to it. */
export function HeldNotice({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation?: Pick<Organisation, "id" | "name">;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  if (useHeld(api, organisation?.id).length === 0) return null;
  const [says, leads, href] =
    organisation === undefined
      ? (["ownProfile.waits", "statements.link", "/decisions"] as const)
      : ([
          "voice.held",
          "statements.voice.title",
          organisationDecisionsHref(organisation.id),
        ] as const);
  return (
    <Panel gap="md" testID="waits">
      <Text>{intl.formatMessage({ id: says }, { name: isolate(organisation?.name ?? "") })}</Text>
      <PillButton label={intl.formatMessage({ id: leads })} {...linkTo(href)} />
    </Panel>
  );
}
