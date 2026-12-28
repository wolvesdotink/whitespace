import { Text } from "@whitespace/ui";
import { type ReactNode, useEffect, useEffectEvent, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Choice } from "../components/Choice";
import type { FocusTarget } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import type { ListSnapshot, PagedList } from "../state/pagedList";

/**
 * The choice of one page, or of none, among those of `list`, such as those
 * that the account is a member of. A page is read when it is picked, so what stands under the
 * choice is known before anything is sent. One that `read` refuses is not
 * chosen, and a sentence says why. Shows nothing while there is nothing to
 * choose, unless something is `needed` or an `unread` one was chosen before,
 * which it reads.
 */
export function PagePick<
  E extends { readonly id: string; readonly name: string },
  T extends { readonly name: string | null },
>({
  list,
  offered,
  shows,
  words,
  page,
  unread,
  needed,
  read,
  editable,
  onOpen,
  onChoose,
  testID,
  blockRef,
  children,
}: {
  list: PagedList<E>;
  /** Whether pages can be chosen at all, beside the one that is. */
  offered: boolean;
  shows: (entry: E) => boolean;
  words: {
    readonly chosen: (name: string) => string;
    readonly change: string;
    readonly none: string;
    /** What stands in the place of the name of a page that nobody names here any more. */
    readonly unnamed: string;
    readonly loading: string;
  };
  page: T | null;
  /** The id of the page chosen before the app ended, while it has not been read again. */
  unread: string | null;
  needed: boolean;
  read: (id: string) => Promise<Outcome<T>>;
  editable: boolean;
  /**
   * Hears the page of an open pick, or null: until it is chosen, or another
   * choice is made, `page` is not what the person asked for. A pick that
   * failed or was refused stays open. One kept as `unread` meanwhile is not
   * read twice.
   */
  onOpen: (id: string | null) => void;
  onChoose: (page: T | null) => void;
  testID: string;
  blockRef?: (view: FocusTarget | null) => void;
  /** What stands under the choice. */
  children?: ReactNode;
}) {
  const intl = useIntl();
  const { first, items, more, refreshing } = useSnapshot<ListSnapshot<E>>(list);
  const [picked, setPicked] = useState<Problem | "reading" | null>(null);
  const picks = useRef(0);
  const last = useRef<string | null>(null);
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
    onOpen(id);
    if (id === null) return onChoose(null);
    const answer = await read(id);
    if (own !== picks.current) return;
    if (!answer.ok) return setPicked(answer.problem);
    setPicked(null);
    onOpen(null);
    onChoose(answer.value);
  };
  // The answer for a choice that left the screen, as that of another author does, sets nothing.
  useEffect(
    () => () => {
      picks.current += 1;
    },
    [],
  );
  const readAgain = useEffectEvent((id: string) => void pick(id));
  useEffect(() => {
    if (unread !== null && unread !== last.current) readAgain(unread);
  }, [unread]);

  const failed = first.kind === "error" ? first : more.kind === "error" ? more : null;
  const open = items.filter(shows);
  const known = needed || page !== null || unread !== null || picked !== null;
  if (!known && (!offered || (open.length === 0 && failed === null))) return null;
  const { chosen, change, none, unnamed, loading } = words;
  const name =
    unread !== null
      ? (items.find(({ id }) => id === unread)?.name ?? unnamed)
      : page === null
        ? none
        : (page.name ?? unnamed);
  return (
    <Choice
      chosen={chosen(isolate(name))}
      change={change}
      choices={[
        ...(offered ? open.map(({ id, name }) => ({ key: id, label: name })) : []),
        { key: null, label: none },
      ]}
      editable={editable}
      onChoose={(id) => void pick(id)}
      testID={testID}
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
          {loading}
        </Text>
      ) : (
        picked !== null && (
          <ProblemNotice
            problem={picked}
            {...(picked.kind !== "not_placed" &&
              picked.kind !== "voice" && {
                action: {
                  label: intl.formatMessage({ id: "common.tryAgain" }),
                  onPress: () => void pick(last.current),
                },
              })}
          />
        )
      )}
      {children}
    </Choice>
  );
}
