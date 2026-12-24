import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { MEMBER_WORDS } from "../members/MemberScreen";
import { VOICES_OFFERED } from "../members/offered";
import { PublicPage } from "../members/PublicPage";
import { Section } from "../members/Section";
import { useLinkTo } from "../navigation/useLinkTo";
import { PersonTitle } from "../page/PersonTitle";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { likersHref, pageHref, publishedByHref } from "../people/routes";
import type { PostMenuProps } from "../profile/PostMenu";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { bylinesOf } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { StoriesLink } from "../stories/StoriesLink";
import type { PublicPage as PublicPageOf } from "./api";
import { reportOrganisationHref } from "./routes";
import { NoticeText, WebsiteMark } from "./WebsiteMark";

const WORDS = { loading: "organisation.loading", missing: "organisationPage.missing" } as const;

/** The public page of an organisation: the same for a member and for anyone else who is signed in. */
export function PublicPageScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const voiceMenu = useCallback(
    ({ role, manages }: PublicPageOf, post: string): PostMenuProps =>
      role === null
        ? {}
        : {
            links: [
              { href: likersHref(post, id), label: intl.formatMessage({ id: "likers.howMany" }) },
              ...(manages
                ? [
                    {
                      href: publishedByHref("post", post, id),
                      label: intl.formatMessage({ id: "publishedBy.title" }),
                    },
                  ]
                : []),
            ],
            ...(role !== "member" && { onDelete: () => api.deletePost(post, id) }),
          },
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
      voiceMenu={voiceMenu}
    >
      {({ name, website, verifiedAt, legalNotice, role }) => (
        <>
          <WebsiteMark website={website} verifiedAt={verifiedAt} />
          <Panel testID="organisation-notice">
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: "organisation.notice" })}
            </Text>
            <NoticeText notice={legalNotice} />
          </Panel>
          <Members api={api} id={id} />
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
