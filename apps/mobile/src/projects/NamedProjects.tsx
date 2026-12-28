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
import { PagedList } from "../state/pagedList";
import type { NamedProject } from "./api";
import { ROLE_WORDS } from "./roles";
import { projectHref } from "./routes";

type Shown = NamedProject & { readonly of: string };

const WORDS = {
  loading: "projects.loading",
  // Shows only once the person stopped in the last one.
  empty: "projects.acting.none",
  rule: null,
  more: "projects.more",
  loadingMore: "projects.loadingMore",
} as const;

const STOPPING: Leaving<Shown> = {
  question: () => "projects.acting.stopConfirm",
  stays: "projects.acting.stopConfirm",
  left: "projects.acting.stopped",
  button: NAMED_LABELS.stopActing,
};

/** The projects in which an organisation named the account to act for it, each with the way out. */
export function NamedProjects({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { announcer } = storesFor(api);
  const [list] = useState(
    () =>
      new PagedList<Shown>(async (cursor) => {
        const answer = await api.projects.listNamed(cursor);
        if (!answer.ok) return answer;
        const { items, nextCursor } = answer.value;
        const ids = [...new Set(items.map(({ organisation }) => organisation))];
        const pages = await Promise.all(ids.map((id) => api.organisations.read(id)));
        const names = new Map(
          pages.flatMap((page) => (page.ok ? [[page.value.id, page.value.name]] : [])),
        );
        const unnamed = intl.formatMessage({ id: "projects.acting.unnamed" });
        const shown = items.map((item) => ({
          ...item,
          of: isolate(names.get(item.organisation) ?? unnamed),
        }));
        return { ok: true, value: { items: shown, nextCursor } };
      }),
  );
  useEffect(() => void list.load(), [list]);
  const change = useChange(useCallback(() => void list.refresh(), [list]));
  const { first, items } = useSnapshot(list);
  const start = useRef<FocusTarget>(null);
  const [stopped, setStopped] = useState(false);
  if (first.kind !== "error" && items.length === 0 && !stopped) return null;
  const stop = (entry: Shown) =>
    void change.run(
      () => api.projectsOf(entry.organisation).setNamed(entry.id, api.account, false),
      () => {
        setStopped(true);
        list.filter((item) => item !== entry);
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
            { organisation: entry.of, role: ROLE_WORDS.name(entry.role, intl) },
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
                    ...linkTo(projectHref(entry.id, entry.organisation)),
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
