import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { AskLink } from "../collaborations/AskScreen";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { askOrganisationHref } from "../collaborations/routes";
import { ShownPartners } from "../collaborations/ShownPartners";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { MEMBER_WORDS } from "../members/MemberScreen";
import { VOICES_OFFERED } from "../members/offered";
import { PublicPage } from "../members/PublicPage";
import { Section } from "../members/Section";
import { RaisedPanel } from "../money/Raised";
import { supportOrganisationHref } from "../money/routes";
import { SupportersLink } from "../money/Supporters";
import { SupportLink } from "../money/SupportScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { PersonTitle } from "../page/PersonTitle";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { PostMenuProps } from "../profile/PostMenu";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { bylinesOf } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { StoriesLink } from "../stories/StoriesLink";
import { ReplacedMainKey } from "../voice/ReplacedMainKey";
import type { PublicPage as PublicPageOf } from "./api";
import { reportOrganisationHref } from "./routes";
import { edits, voiceMenu } from "./voiceMenu";
import { NoticeText, WebsiteMark } from "./WebsiteMark";

const WORDS = { loading: "organisation.loading", missing: "organisationPage.missing" } as const;

/** The public page of an organisation: the same for a member and for anyone else who is signed in. */
export function PublicPageScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const menu = useCallback(
    ({ role }: PublicPageOf, post: string): PostMenuProps =>
      role === null ? {} : voiceMenu(api, intl, { organisation: id, role, post }),
    [api, intl, id],
  );
  return (
    <PublicPage
      api={api}
      id={id}
      kind="organisation"
      read={api.organisations.readPublicPage}
      words={WORDS}
      followable={VOICES_OFFERED}
      voiceMenu={menu}
      edits={({ role }) => edits(role)}
    >
      {({ name, website, verifiedAt, legalNotice, role }, refresh) => (
        <>
          {VOICES_OFFERED && (
            <ReplacedMainKey api={api} id={id} page={{ name, website }} onAgreed={refresh} />
          )}
          <SupportLink api={api} of={id} href={supportOrganisationHref(id)} />
          <RaisedPanel api={api} account={id} />
          <SupportersLink api={api} account={id} />
          <WebsiteMark website={website} verifiedAt={verifiedAt} />
          <Panel testID="organisation-notice">
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: "organisation.notice" })}
            </Text>
            <NoticeText notice={legalNotice} />
          </Panel>
          {COLLABORATIONS_OFFERED && (
            <AskLink api={api} account={id} href={askOrganisationHref(id)} />
          )}
          <Members api={api} id={id} />
          <ShownPartners api={api} account={id} isOrganisation />
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {VOICES_OFFERED && <StoriesLink api={api} account={id} role={role} />}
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

const SHOWN_WORDS: EntriesWords = {
  ...MEMBER_WORDS,
  empty: "organisationPage.noMembers",
};

/** Who shows that they belong to the organisation, read once asked for. */
function Members({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [open, setOpen] = useState(false);
  const [members] = useState(
    () =>
      new PagedList(async (cursor) => {
        const answer = await api.organisations.readShownMembers(id, cursor);
        if (!answer.ok) return answer;
        const { items, nextCursor } = answer.value;
        const bylines = await bylinesOf(api, items);
        const named = items.map((account) => ({
          id: account,
          byline: bylines.get(account) ?? { kind: "unknown" as const },
        }));
        return { ok: true, value: { items: named, nextCursor } };
      }),
  );
  return (
    <Section title={intl.formatMessage({ id: "organisation.members" })}>
      <View style={{ flexDirection: "row" }}>
        <PillButton
          label={intl.formatMessage({
            id: open ? "projectPage.hideMembers" : "projectPage.showMembers",
          })}
          onPress={() => {
            if (!open) void members.refresh();
            setOpen(!open);
          }}
        />
      </View>
      {open && (
        <PagedEntries list={members} words={SHOWN_WORDS} testID="members">
          {({ id: account, byline }) => (
            <Panel testID="member">
              <BylineView
                byline={bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, account)))}
              />
              <PersonTitle title={byline.kind === "profile" ? byline.profile.title : null} />
            </Panel>
          )}
        </PagedEntries>
      )}
    </Section>
  );
}
