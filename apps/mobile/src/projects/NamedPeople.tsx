import { Panel, Text } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { managesPage } from "../members/api";
import { MEMBER_WORDS, withNames } from "../members/MemberScreen";
import { Section } from "../members/Section";
import type { Change } from "../members/useChange";
import { AskingButton } from "../messages/AskingButton";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Organisation } from "../organisations/api";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { PagedList } from "../state/pagedList";

/**
 * The members of an organisation, for its owners and admins: which of them
 * act for it in the project, and a button that names one or takes it back.
 */
export function NamedPeople({
  api,
  project,
  organisation: { id, name },
  archived,
  change,
}: {
  api: AccountApi;
  project: string;
  organisation: Pick<Organisation, "id" | "name">;
  /** Whether the project takes no new name. */
  archived: boolean;
  change: Change;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { announcer, projects } = storesFor(api);
  const [requests] = useState(() => api.projectsOf(id));
  const [named, again] = useRead(
    useCallback(() => requests.readNamed(project), [requests, project]),
    false,
  );
  const [members] = useState(
    () =>
      new PagedList(async (cursor) =>
        withNames(api, await api.organisations.readMembers(id, cursor)),
      ),
  );
  useEffect(() => void members.load(), [members]);
  // A refusal can mean that another admin changed something.
  useEffect(() => {
    if (change.failed !== null) void again();
  }, [change.failed, again]);
  const start = useRef<FocusTarget>(null);
  const of = isolate(name);
  // The button leaves with a name that nobody can give again here.
  const set = (account: string, who: string, acts: boolean, leaves: boolean) =>
    void change.run(
      () => requests.setNamed(project, account, acts),
      () => {
        if (!acts && account === api.account) projects.stopped(project, id);
        // On its own: "Try again" after a failed read must not name somebody
        // anew who stopped meanwhile.
        void again().then((read) => {
          if (leaves || !read.ok) focus(start.current);
        });
        announcer.say(acts ? "projects.named.added" : "projects.named.takenBack", {
          name: who,
          of,
        });
      },
    );
  return (
    <Section title={intl.formatMessage({ id: "projects.named.title" }, { of })} start={start}>
      <Text>{intl.formatMessage({ id: "projects.named.rule" }, { of })}</Text>
      {named?.ok === false && (
        <ProblemNotice
          problem={named.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void again(),
          }}
        />
      )}
      {named?.ok && (
        <PagedEntries list={members} words={{ ...MEMBER_WORDS, rule: null }} testID="colleagues">
          {({ account, role, byline: read }) => {
            const byline = bylineOf(read, intl, (handle) => linkTo(pageHref(handle, account)));
            const who = isolate(byline.name);
            const manages = managesPage({ role });
            const acts = named.value.includes(account);
            const button = acts ? NAMED_LABELS.unnameForProject : NAMED_LABELS.nameForProject;
            return (
              <Panel testID="colleague">
                <BylineView byline={byline} />
                {(manages || acts) && (
                  <Text variant="caption" tone="muted">
                    {intl.formatMessage({
                      id: manages ? "projects.named.byRole" : "projects.named.acts",
                    })}
                  </Text>
                )}
                {(acts || (!manages && !archived)) && (
                  <AskingButton
                    label={intl.formatMessage({ id: button.label })}
                    name={intl.formatMessage({ id: button.name }, { name: who })}
                    busy={change.busy}
                    onPress={() => set(account, who, !acts, acts && (manages || archived))}
                  />
                )}
              </Panel>
            );
          }}
        </PagedEntries>
      )}
    </Section>
  );
}
