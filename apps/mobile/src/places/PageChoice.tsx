import type { MessageId } from "@whitespace/i18n";
import { Text } from "@whitespace/ui";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { Choice } from "../components/Choice";
import type { FocusTarget } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { Entry } from "../members/api";
import { PROJECTS_OFFERED, VOICES_OFFERED } from "../members/offered";
import type { AccountApi } from "../session/controller";
import type { PageKind, Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { ListSnapshot } from "../state/pagedList";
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
  { name, readers, publicAt, takesPosts, hidesMembership }: PlacePage,
  hidden: boolean,
  intl: IntlShape,
): string {
  if (name === null) return intl.formatMessage({ id: "places.left" });
  const date = publicAt === null ? null : new Date(publicAt * 1000);
  const ids: readonly MessageId[] = [
    hidden && readers === "everyone" ? "places.hidden" : `places.${readers}`,
    ...(date ? ["places.until" as const] : []),
    ...(hidesMembership ? ["places.hiddenMember" as const] : []),
    ...(readers === "members" && !date ? ["places.whenPublic" as const] : []),
    ...(takesPosts ? [] : ["places.stays" as const]),
  ];
  return ids.map((id) => intl.formatMessage({ id }, { name: isolate(name), date })).join(" ");
}

/**
 * On which organisation's page, or in which project, a post of the account
 * shows, among those it is a member of. A page is read when it is picked,
 * so what stands under the choice says who sees the post there before
 * anything is sent. One that takes no post is not chosen, and a sentence
 * says why. Shows nothing for a member of none, unless the post `stands` on
 * one or an `unread` one was chosen before, which it reads.
 */
export function PageChoice({
  api,
  kind,
  page,
  unread = null,
  stands = unread !== null,
  hidden,
  editable,
  onOpen,
  onChoose,
  blockRef,
}: {
  api: AccountApi;
  kind: PageKind;
  page: PlacePage | null;
  /** The id of the chosen page while nothing says yet who sees a post there. */
  unread?: string | null;
  stands?: boolean;
  /** Whether the project chosen beside it hides the post on this page. */
  hidden: boolean;
  editable: boolean;
  /**
   * Hears whether a pick is open: until its page is chosen, or another
   * choice is made, `page` is not what the person asked for. A pick that
   * failed or was refused stays open.
   */
  onOpen: (open: boolean) => void;
  onChoose: (page: PlacePage | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  const list = storesFor(api)[`${kind}s`];
  const { first, items, more, refreshing } =
    useSnapshot<ListSnapshot<Entry<string> & { readonly archived?: boolean }>>(list);
  const [picked, setPicked] = useState<Problem | "reading" | null>(null);
  const picks = useRef(0);
  const last = useRef<string | null>(null);
  const offered = OFFERED[kind];
  useEffect(() => {
    if (offered) void list.load();
  }, [offered, list]);
  // Every page, not the first ones alone: nothing here says that there are more.
  const next = offered && !refreshing && more.kind === "idle" ? more.cursor : null;
  useEffect(() => {
    if (next !== null) void list.loadMore();
  }, [next, list]);

  const pick = async (id: string | null) => {
    picks.current += 1;
    const own = picks.current;
    last.current = id;
    setPicked(id === null ? null : "reading");
    onOpen(id !== null);
    if (id === null) return onChoose(null);
    const answer = await readPlacePage(api, kind, id);
    if (own !== picks.current) return;
    if (!answer.ok) return setPicked(answer.problem);
    const { readers, takesPosts } = answer.value;
    if (!takesPosts) return setPicked({ kind: "not_placed", why: "no_member" });
    if (readers === "nobody") return setPicked({ kind: "not_placed", why: "not_public" });
    setPicked(null);
    onOpen(false);
    onChoose(answer.value);
  };
  const readAgain = useEffectEvent((id: string) => void pick(id));
  useEffect(() => {
    if (unread !== null) readAgain(unread);
  }, [unread]);

  const failed = first.kind === "error" ? first : more.kind === "error" ? more : null;
  const open = items.filter(({ archived }) => !archived);
  const needed = page !== null || stands || picked !== null;
  if (!needed && (!offered || (open.length === 0 && failed === null))) return null;
  const none = intl.formatMessage({ id: "places.none" });
  const unnamed = intl.formatMessage({ id: "places.unnamed" });
  const name =
    unread !== null
      ? (items.find(({ id }) => id === unread)?.name ?? unnamed)
      : page === null
        ? none
        : (page.name ?? unnamed);
  return (
    <Choice
      chosen={intl.formatMessage({ id: WORDS[kind].chosen }, { name: isolate(name) })}
      change={intl.formatMessage({ id: WORDS[kind].change })}
      choices={[
        ...(offered ? open.map(({ id, name }) => ({ key: id, label: name })) : []),
        { key: null, label: none },
      ]}
      editable={editable}
      onChoose={(id) => void pick(id)}
      testID={`choose-${kind}`}
      {...(blockRef && { blockRef })}
    >
      {failed !== null && (
        <ProblemNotice
          problem={failed.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void (first.kind === "error" ? list.retry() : list.loadMore()),
          }}
        />
      )}
      {picked === "reading" ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "places.loading" })}
        </Text>
      ) : (
        picked !== null && (
          <ProblemNotice
            problem={picked}
            {...(picked.kind !== "not_placed" && {
              action: {
                label: intl.formatMessage({ id: "common.tryAgain" }),
                onPress: () => void pick(last.current),
              },
            })}
          />
        )
      )}
      {page !== null && (
        <View testID={`meaning-${kind}`} aria-live="polite">
          <Text variant="caption" tone="muted">
            {meaning(page, hidden, intl)}
          </Text>
        </View>
      )}
    </Choice>
  );
}
