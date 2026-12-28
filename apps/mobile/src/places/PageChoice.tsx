import type { MessageId } from "@whitespace/i18n";
import { Text } from "@whitespace/ui";
import { useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";
import type { Speaker } from "../compose/voices";
import { isolate } from "../i18n/isolate";
import { PROJECTS_OFFERED, VOICES_OFFERED } from "../members/offered";
import type { ProjectEntry } from "../projects/api";
import type { AccountApi, Outcome } from "../session/controller";
import type { PageKind } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { PagePick } from "./PagePick";
import { type PlacePage, readPlacePage } from "./pages";

const WORDS = {
  organisation: { chosen: "places.organisation", change: "places.changeOrganisation" },
  project: { chosen: "places.project", change: "places.changeProject" },
} as const satisfies Record<PageKind, Record<string, MessageId>>;

const OFFERED: Record<PageKind, boolean> = {
  organisation: VOICES_OFFERED,
  project: PROJECTS_OFFERED,
};

/** Who sees the post there, and who can take it off. */
function meaning(
  { name, readers, publicAt, publicWithPart, takesPosts, hidesMembership }: PlacePage,
  hidden: boolean,
  voice: Speaker | null,
  intl: IntlShape,
): string {
  if (name === null && voice === null) return intl.formatMessage({ id: "places.left" });
  const date = publicAt === null ? null : new Date(publicAt * 1000);
  const values = { name: isolate(name ?? ""), date, organisation: isolate(voice?.name ?? "") };
  if (voice !== null) {
    if (name === null) return intl.formatMessage({ id: "places.voice.left" }, values);
    const ids: readonly MessageId[] = [
      readers === "nobody" ? "places.nobody" : `places.voice.${readers}`,
      ...(date ? ["places.voice.until" as const] : []),
      ...(publicWithPart ? ["places.voice.withPart" as const] : []),
      ...(readers === "members" && !date && !publicWithPart
        ? ["places.voice.whenPublic" as const]
        : []),
      ...(takesPosts ? [] : ["places.voice.stays" as const]),
    ];
    return ids.map((id) => intl.formatMessage({ id }, values)).join(" ");
  }
  const ids: readonly MessageId[] = [
    hidden && readers === "everyone" ? "places.hidden" : `places.${readers}`,
    ...(date ? ["places.until" as const] : []),
    ...(hidesMembership ? ["places.hiddenMember" as const] : []),
    ...(publicWithPart ? ["places.withPart" as const] : []),
    ...(readers === "members" && !date && !publicWithPart ? ["places.whenPublic" as const] : []),
    ...(takesPosts ? [] : ["places.stays" as const]),
  ];
  return ids.map((id) => intl.formatMessage({ id }, values)).join(" ");
}

/** The projects in which `organisation` named the account to act for it. */
const namedIn = (api: AccountApi, organisation: string) =>
  new PagedList<ProjectEntry>(async (cursor) => {
    const answer = await api.projects.listNamed(cursor);
    if (!answer.ok) return answer;
    const items = answer.value.items.filter((entry) => entry.organisation === organisation);
    return { ok: true, value: { ...answer.value, items } };
  });

/**
 * On which organisation's page, or in which project, a post of the account
 * shows, among those it is a member of (`PagePick`). What stands under the
 * choice says who sees the post there before anything is sent. A post by
 * `voice` is offered the projects in which the account acts for that
 * organisation: all of its own for its owners and admins, and for an editor
 * those for which it named them.
 */
export function PageChoice({
  api,
  kind,
  voice = null,
  page,
  unread = null,
  stands = false,
  hidden,
  editable,
  onOpen,
  onChoose,
  blockRef,
}: {
  api: AccountApi;
  kind: PageKind;
  /** The organisation that the post is by. The same while the choice is on screen. */
  voice?: Speaker | null;
  page: PlacePage | null;
  /** The id of the chosen page while nothing says yet who sees a post there. */
  unread?: string | null;
  /** Whether the post stands on one already. */
  stands?: boolean;
  /** Whether the project chosen beside it hides the post on this page. */
  hidden: boolean;
  editable: boolean;
  onOpen: (open: boolean) => void;
  onChoose: (page: PlacePage | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  const stores = storesFor(api);
  const [projects] = useState(() => {
    if (voice === null) return stores.projects.own;
    return voice.manages ? stores.projects.of(voice.id) : namedIn(api, voice.id);
  });
  const read = async (id: string): Promise<Outcome<PlacePage>> => {
    const answer = await readPlacePage(api, kind, id, voice?.id);
    if (!answer.ok) return answer;
    const { readers, takesPosts } = answer.value;
    const refuse = (why: "no_member" | "not_public") =>
      ({ ok: false, problem: { kind: "not_placed", why } }) as const;
    if (!takesPosts) return refuse("no_member");
    return readers === "nobody" ? refuse("not_public") : answer;
  };
  const shared = {
    offered: OFFERED[kind],
    words: {
      chosen: (name: string) => intl.formatMessage({ id: WORDS[kind].chosen }, { name }),
      change: intl.formatMessage({ id: WORDS[kind].change }),
      none: intl.formatMessage({ id: "places.none" }),
      unnamed: intl.formatMessage({ id: "places.unnamed" }),
      loading: intl.formatMessage({ id: "places.loading" }),
    },
    page,
    unread,
    needed: stands,
    read,
    editable,
    onOpen: (id: string | null) => onOpen(id !== null),
    onChoose,
    testID: `choose-${kind}`,
    ...(blockRef && { blockRef }),
    children: page !== null && (
      <View testID={`meaning-${kind}`} aria-live="polite">
        <Text variant="caption" tone="muted">
          {meaning(page, hidden, voice, intl)}
        </Text>
      </View>
    ),
  };
  return kind === "project" ? (
    <PagePick list={projects} shows={({ archived }) => !archived} {...shared} />
  ) : (
    <PagePick list={stores.organisations} shows={() => true} {...shared} />
  );
}
