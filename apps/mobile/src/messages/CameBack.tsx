import type { MessageId } from "@whitespace/i18n";
import { Notice, Panel, PillButton, Text } from "@whitespace/ui";
import { type RefObject, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { useLinkTo } from "../navigation/useLinkTo";
import { MarkLine } from "../page/MarkLine";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { AskingButton } from "./AskingButton";
import { type NameOf, whyNotChanged } from "./group";
import type { ConversationStore, GroupFailure, MessagesSnapshot } from "./store";

/** The sentence that asks about an account, and what stands in it. */
export type WhoAsked = {
  readonly account: string;
  readonly id: MessageId;
  readonly values: { readonly name: string; readonly date: Date };
};

/**
 * How the page of a person, or of the group `group`, asks about `account`. In a
 * group it says first that one yes counts for all: whoever says it lets the
 * account in for the others too (docs/protocol/directory.md, section 8.8).
 */
export function askedOf(
  store: ConversationStore,
  group: string | null,
  account: string,
  nameOf: NameOf,
): WhoAsked | null {
  const back = store.cameBack(account);
  if (back === null || !back.asks) return null;
  const id =
    group === null
      ? "messages.cameBack.question"
      : store.isInside(group, account)
        ? "messages.cameBack.questionInside"
        : "messages.cameBack.questionGroup";
  return { account, id, values: { name: nameOf(account), date: new Date(back.at * 1000) } };
}

/**
 * Asks whether somebody who came back by mail is still the same person. No new
 * device of theirs reads anything here before a yes. Nothing presses for one:
 * "not now" leaves a line, from which the person can answer later.
 */
export function AskWhoItIs({
  store,
  asked: { account, id, values },
  top: given,
  onYes,
}: {
  store: ConversationStore;
  asked: WhoAsked;
  /** Of `useWhoAsked`, for the question that it says. */
  top: RefObject<FocusTarget | null> | null;
  onYes: () => void;
}) {
  const intl = useIntl();
  const [later, setLater] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<GroupFailure | null>(null);
  const own = useRef<FocusTarget>(null);
  const top = given ?? own;
  const was = useRef(later);
  useEffect(() => {
    // The button that had the focus is gone.
    if (was.current !== later) refocus(top.current);
    was.current = later;
  }, [later, top]);
  const yes = async () => {
    setBusy(true);
    setFailure(null);
    const done = await store.isThem(account);
    setBusy(false);
    if ("id" in done) onYes();
    else setFailure(done);
  };
  return (
    <Panel gap="md" testID="came-back-asks">
      <View ref={top} tabIndex={-1}>
        <Text>
          {later
            ? intl.formatMessage({ id: "messages.cameBack.later" }, { name: values.name })
            : intl.formatMessage({ id }, values)}
        </Text>
      </View>
      {later ? (
        <PillButton
          label={intl.formatMessage({ id: "messages.cameBack.again" })}
          onPress={() => setLater(false)}
        />
      ) : (
        <>
          {failure !== null && (
            <Notice testID="group-failed" text={whyNotChanged(failure, "", intl)} />
          )}
          <AskingButton
            label={intl.formatMessage({ id: "messages.cameBack.yes" })}
            busy={busy}
            onPress={() => void yes()}
          />
          <PillButton
            label={intl.formatMessage({ id: "messages.cameBack.notNow" })}
            disabled={busy}
            onPress={() => setLater(true)}
          />
        </>
      )}
    </Panel>
  );
}

/**
 * Says the question once it comes up while the page is in `front`. What it
 * gives is for the question itself: focus goes there if it was on the button
 * that started a conversation, which is gone. Once the question is gone, focus
 * that was in it goes to the next one, or to the `top` of the page. `undefined`
 * while the page does not know.
 */
export function useWhoAsked(
  api: AccountApi,
  asked: WhoAsked | null | undefined,
  front: boolean,
  top: RefObject<FocusTarget | null>,
): RefObject<FocusTarget | null> {
  const view = useRef<FocusTarget>(null);
  const { announcer } = storesFor(api);
  const before = useRef(asked);
  useEffect(() => {
    const was = before.current;
    before.current = asked;
    if (!front || asked === undefined) return;
    if (asked === null) {
      if (was) refocus(top.current);
      return;
    }
    if (was === null) announcer.say(asked.id, asked.values);
    if (was !== undefined && was?.account !== asked.account) refocus(view.current);
  }, [announcer, asked, front, top]);
  return view;
}

/** That somebody on the page got a new key by email, for 90 days and while nothing asks about it. */
export function CameBackMark({
  account,
  at,
  people,
  nameOf,
}: {
  account: string;
  at: number;
  people: MessagesSnapshot["people"];
  nameOf: NameOf;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const byline = people.get(account);
  const open = (handle: string) => linkTo(pageHref(handle, account));
  return (
    <MarkLine
      text={intl.formatMessage(
        { id: "messages.cameBack.mark" },
        { name: nameOf(account), date: new Date(at * 1000) },
      )}
      page={byline && bylineOf(byline, intl, open).open}
      testID="came-back"
    />
  );
}
