import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi } from "../session/controller";
import type { SplitApi } from "./api";
import { projectSharesHref, projectSupportHref } from "./routes";
import { useRead, useReadOnReturn } from "./useRead";

/** Whether `account` accepted a share of the project's money, as far as the reader may know. */
export async function getsMoney(
  money: SplitApi,
  project: string,
  account: string,
): Promise<boolean> {
  const split = await money.readSplit(project);
  return (
    split.ok && split.value.shares.some(({ member, accepted }) => member === account && accepted)
  );
}

/** A member's way to the money of a project. Nothing stands here while the hub takes no payments. */
export function ProjectMoney({ api, project }: { api: AccountApi; project: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer, again] = useRead(useCallback(() => api.money.readSplit(project), [api, project]));
  // The page of the shares changes what stands here.
  useReadOnReturn(again);
  if (!answer?.ok) return null;
  const waits = answer.value.shares.some(
    ({ member, accepted }) => member === api.account && !accepted,
  );
  const { purpose_missing: missing } = answer.value;
  return (
    <Panel gap="lg" testID="project-money">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "money.project.body" })}</Text>
      {waits && <Text>{intl.formatMessage({ id: "money.shares.waitsForYou" })}</Text>}
      {missing && <Text>{intl.formatMessage({ id: "money.fund.missing" })}</Text>}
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
