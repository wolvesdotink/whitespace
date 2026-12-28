import { Panel } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { LeavePart, type Leaving } from "../members/MembershipsScreen";
import { Section } from "../members/Section";
import { ChangeNotice, useChange } from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { ActingEntry } from "../state/projectLists";
import { ROLE_WORDS } from "./roles";
import { projectHref } from "./routes";

const WORDS = {
  loading: "projects.loading",
  // Shows only once the person stopped in the last one.
  empty: "projects.acting.none",
  rule: null,
  more: "projects.more",
  loadingMore: "projects.loadingMore",
} as const;

const STOPPING: Leaving<ActingEntry> = {
  question: () => "projects.acting.stopConfirm",
  stays: "projects.acting.stopConfirm",
  left: "projects.acting.stopped",
  button: NAMED_LABELS.stopActing,
};

/** The projects in which an organisation named the account to act for it, each with the way out. */
export function NamedProjects({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { announcer, projects } = storesFor(api);
  const list = projects.named;
  useEffect(() => void list.refresh(), [list]);
  const change = useChange(useCallback(() => void list.refresh(), [list]));
  const { first, items } = useSnapshot(list);
  const start = useRef<FocusTarget>(null);
  const [stopped, setStopped] = useState(false);
  if (first.kind !== "error" && items.length === 0 && !stopped) return null;
  const stop = (entry: ActingEntry) =>
    void change.run(
      () => api.projectsOf(entry.organisation).setNamed(entry.project, api.account, false),
      () => {
        setStopped(true);
        projects.stopped(entry.project, entry.organisation);
        focus(start.current);
        announcer.say(STOPPING.left, { name: isolate(entry.name) });
      },
    );
  return (
    <Section title={intl.formatMessage({ id: "projects.acting.title" })} start={start}>
      <ChangeNotice change={change} />
      <PagedEntries list={list} words={WORDS} testID="acting-projects">
        {(entry) => {
          const line = intl.formatMessage(
            { id: entry.archived ? "projects.acting.roleArchived" : "projects.acting.role" },
            {
              organisation: isolate(
                entry.of ?? intl.formatMessage({ id: "projects.acting.unnamed" }),
              ),
              role: ROLE_WORDS.name(entry.role, intl),
            },
          );
          return (
            <Panel testID="acting-project">
              <BylineView
                byline={{
                  // The space keeps the name apart from the line, as in `MembershipsScreen`.
                  name: `${entry.name} `,
                  handle: line,
                  open: {
                    label: intl.formatMessage(
                      { id: "projects.open" },
                      { name: isolate(entry.name), role: line },
                    ),
                    ...linkTo(projectHref(entry.project, entry.organisation)),
                  },
                }}
              />
              <LeavePart
                entry={entry}
                leaving={STOPPING}
                change={change}
                leave={() => stop(entry)}
              />
            </Panel>
          );
        }}
      </PagedEntries>
    </Section>
  );
}
