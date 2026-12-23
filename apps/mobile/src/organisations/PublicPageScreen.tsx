import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { VOICES_OFFERED } from "../members/offered";
import { PublicPage } from "../members/PublicPage";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { reportOrganisationHref } from "./routes";
import { NoticeText, WebsiteMark } from "./WebsiteMark";

const WORDS = { loading: "organisation.loading", missing: "organisationPage.missing" } as const;

/** The public page of an organisation: the same for a member and for anyone else who is signed in. */
export function PublicPageScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  return (
    <PublicPage
      api={api}
      id={id}
      kind="organisation"
      read={api.organisations.readPublicPage}
      words={WORDS}
      followable={VOICES_OFFERED}
    >
      {({ name, website, verifiedAt, legalNotice }) => (
        <>
          <WebsiteMark website={website} verifiedAt={verifiedAt} />
          <Panel testID="organisation-notice">
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: "organisation.notice" })}
            </Text>
            <NoticeText notice={legalNotice} />
          </Panel>
          <View style={{ flexDirection: "row" }}>
            <ReportPageLink
              href={reportOrganisationHref(id)}
              labels="reportOrganisation"
              name={name}
            />
          </View>
        </>
      )}
    </PublicPage>
  );
}
