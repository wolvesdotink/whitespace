import { IconButton, Panel, Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { PageHeader } from "../page/PageHeader";
import { useLeave } from "../people/useLeave";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi, Outcome } from "../session/controller";
import { pageRefusal } from "../session/problems";
import { ShareButton } from "../share/ShareButton";
import type { PublicPage } from "./api";
import { reportOrganisationHref } from "./routes";
import { NoticeText, WebsiteMark } from "./WebsiteMark";

/**
 * The public page of an organisation, the same for a member and for anyone
 * else who is signed in. One that is not verified, one that a moderator
 * removed and one that does not exist read the same.
 */
export function PublicPageScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const leave = useLeave();
  const [answer, setAnswer] = useState<Outcome<PublicPage> | null>(null);
  const read = useCallback(async () => {
    setAnswer(null);
    setAnswer(await api.organisations.readPublicPage(id));
  }, [api, id]);
  useEffect(() => void read(), [read]);
  return (
    <ActionScreen testID="organisation-page">
      <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      {answer === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "organisation.loading" })}
        </Text>
      ) : answer.ok ? (
        <Found id={id} page={answer.value} />
      ) : pageRefusal(answer.problem) === "not_found" ? (
        <Panel testID="organisation-page-missing">
          <Text aria-live="polite">{intl.formatMessage({ id: "organisationPage.missing" })}</Text>
        </Panel>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void read(),
          }}
        />
      )}
    </ActionScreen>
  );
}

function Found({ id, page }: { id: string; page: PublicPage }) {
  const intl = useIntl();
  return (
    <>
      <PageHeader
        name={page.name}
        description={page.description}
        actions={<ShareButton organisation={id} />}
      />
      <WebsiteMark website={page.website} verifiedAt={page.verifiedAt} />
      <Panel testID="organisation-notice">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "organisation.notice" })}
        </Text>
        <NoticeText notice={page.legalNotice} />
      </Panel>
      <View style={{ flexDirection: "row" }}>
        <ReportPageLink
          href={reportOrganisationHref(id)}
          labels="reportOrganisation"
          name={page.name}
        />
      </View>
    </>
  );
}
