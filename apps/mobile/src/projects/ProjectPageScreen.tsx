import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { MEMBER_WORDS, withNames } from "../members/MemberScreen";
import { PROJECTS_OFFERED } from "../members/offered";
import { PublicPage } from "../members/PublicPage";
import { Section } from "../members/Section";
import { RaisedPanel } from "../money/Raised";
import { supportProjectHref } from "../money/routes";
import { SupportersLink } from "../money/Supporters";
import { SupportLink } from "../money/SupportScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { ProjectStoriesLink } from "../stories/StoriesLink";
import { ROLE_WORDS } from "./roles";
import { reportProjectHref } from "./routes";

const WORDS = { loading: "project.loading", missing: "projectPage.missing" } as const;

/** The public page of a project, which also says who its members are. */
export function ProjectPageScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  return (
    <PublicPage
      api={api}
      id={id}
      kind="project"
      read={api.projects.readPublicPage}
      words={WORDS}
      followable
    >
      {({ name, archived }) => (
        <>
          {PROJECTS_OFFERED && <ProjectStoriesLink api={api} project={id} member={false} />}
          <SupportLink api={api} of={id} project href={supportProjectHref(id)} />
          <RaisedPanel api={api} account={id} />
          <SupportersLink api={api} account={id} />
          {archived && (
            <Text tone="muted">{intl.formatMessage({ id: "projectPage.archived" })}</Text>
          )}
          <Members api={api} id={id} />
          <View style={{ flexDirection: "row" }}>
            <ReportPageLink href={reportProjectHref(id)} labels="reportProject" name={name} />
          </View>
        </>
      )}
    </PublicPage>
  );
}

/**
 * Who owns the project, and the members once asked for, so that a long list
 * does not stand before the posts. The hub names the owner only in its list,
 * newest first: in a project of more than one page the name can wait for a later one.
 */
function Members({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [open, setOpen] = useState(false);
  const [members] = useState(
    () =>
      new PagedList(async (cursor) => withNames(api, await api.projects.readMembers(id, cursor))),
  );
  useEffect(() => void members.load(), [members]);
  const { first, items } = useSnapshot(members);
  const named = items.map(({ id, role, account, byline }) => ({
    id,
    role,
    byline: bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, account))),
  }));
  const owner = named.find(({ role }) => role === "owner");
  return (
    <Section title={intl.formatMessage({ id: "organisation.members" })}>
      {owner !== undefined && (
        <Text testID="project-owner">
          {intl.formatMessage({ id: "projectPage.owner" }, { name: isolate(owner.byline.name) })}
        </Text>
      )}
      <View style={{ flexDirection: "row" }}>
        <PillButton
          label={intl.formatMessage({
            id: open ? "projectPage.hideMembers" : "projectPage.showMembers",
          })}
          onPress={() => setOpen(!open)}
        />
      </View>
      {(open || first.kind === "error") && (
        <PagedEntries list={members} words={MEMBER_WORDS} testID="members">
          {({ id }) => {
            const member = named.find((one) => one.id === id);
            return (
              member && (
                <Panel testID="member">
                  <BylineView byline={member.byline} />
                  <Text tone="muted">
                    {intl.formatMessage(
                      { id: "organisation.role" },
                      { role: ROLE_WORDS.name(member.role, intl) },
                    )}
                  </Text>
                </Panel>
              )
            );
          }}
        </PagedEntries>
      )}
    </Section>
  );
}
