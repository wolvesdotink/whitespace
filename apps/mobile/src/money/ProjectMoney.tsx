import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi } from "../session/controller";
import { projectSharesHref, projectSupportHref } from "./routes";
import { useRead } from "./useRead";

/** A member's way to the money of a project. Nothing stands here while the hub takes no payments. */
export function ProjectMoney({ api, project }: { api: AccountApi; project: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer] = useRead(useCallback(() => api.money.readSplit(project), [api, project]));
  if (!answer?.ok) return null;
  const waits = answer.value.shares.some(
    ({ member, accepted }) => member === api.account && !accepted,
  );
  return (
    <Panel gap="lg" testID="project-money">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "money.project.body" })}</Text>
      {waits && <Text>{intl.formatMessage({ id: "money.shares.waitsForYou" })}</Text>}
      <PillButton
        label={intl.formatMessage({ id: "money.shares.title" })}
        {...linkTo(projectSharesHref(project))}
      />
      <PillButton
        label={intl.formatMessage({ id: "money.project.received" })}
        {...linkTo(projectSupportHref(project))}
      />
    </Panel>
  );
}
