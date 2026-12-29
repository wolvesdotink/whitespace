import { Notice, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { MessageField } from "../messages/MessageField";
import { conversationHref } from "../messages/routes";
import { type StoryAnswer as Answer, answerTo } from "../messages/store";
import { OpeningState, useConversations } from "../messages/useConversations";
import { useLinkTo } from "../navigation/useLinkTo";
import { useStateOf } from "../people/FollowControl";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";

type Written = Extract<Answer, { written: unknown }>["written"];

/** What the person reads of an answer that is written down. */
const SAID = {
  sent: "stories.answerSent",
  received: "stories.answerSent",
  waiting: "stories.answerWaiting",
  late: "stories.answerLate",
  // The hub gives no reason, so neither does the app.
  refused: "messages.notReachable",
} as const satisfies Record<Written, string>;

/**
 * The field that answers the story `story` of `account` with a private message.
 * The hub learns that a message goes to `account`, as with any other, and not
 * which story it answers. That the person blocks `account` is read here and not
 * with the stories: beside their unsigned read it would say who reads them.
 */
export function StoryAnswer({
  api,
  account,
  name,
  story,
  ended,
  onClose,
}: {
  api: AccountApi;
  account: string;
  /** The author's name, isolated. */
  name: string;
  story: string;
  /** Whether the story ended since the person began to answer it. */
  ended: boolean;
  onClose: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { store, phase, problem } = useConversations(api, null);
  const { blockStore } = storesFor(api);
  useEffect(() => blockStore.watch(account), [blockStore, account]);
  const block = useStateOf(blockStore, account);
  const blocked = block.kind === "ready" && block.on;
  const [written, setWritten] = useState<Written | null>(null);
  const field = useRef<FocusTarget>(null);
  const said = useRef<FocusTarget>(null);
  // The button that opened this is gone, and later the field.
  useEffect(() => {
    focus(written === null && !blocked ? field.current : said.current);
  }, [written, blocked]);
  let body: React.ReactElement;
  if (written !== null || blocked) {
    const id = written === null ? "messages.blocked" : SAID[written];
    body = (
      <>
        <View ref={said} tabIndex={-1} testID="story-answered">
          <Text>{intl.formatMessage({ id }, { name })}</Text>
        </View>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton label={intl.formatMessage({ id: "stories.answerDone" })} onPress={onClose} />
          <PillButton
            label={intl.formatMessage({ id: "messages.title" })}
            {...linkTo(conversationHref(account))}
          />
        </View>
      </>
    );
  } else {
    body = (
      <>
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "stories.answerWho" }, { name })}
        </Text>
        <MessageField
          ref={field}
          label={intl.formatMessage({ id: "stories.answerLabel" }, { name })}
          draft={answerTo(story)}
          store={store}
          ready={phase === "ready"}
          send={async (text) => {
            const answer = await store.answer(account, story, text);
            if ("failed" in answer) return answer.failed;
            setWritten(answer.written);
            return null;
          }}
          refused={
            <Notice
              testID="not-reachable"
              text={intl.formatMessage({ id: "messages.notReachable" }, { name })}
            />
          }
          beside={(busy) => (
            <PillButton
              label={intl.formatMessage({ id: "common.cancel" })}
              disabled={busy}
              onPress={() => {
                // Nobody can open an ended story again, and its words with it.
                if (ended) store.write(answerTo(story), "");
                onClose();
              }}
            />
          )}
        />
        <OpeningState store={store} phase={phase} problem={problem} />
      </>
    );
  }
  return (
    <View testID="story-answer" style={{ gap: theme.space.md }}>
      {ended && written === null && (
        <Text role="alert">{intl.formatMessage({ id: "stories.answerEnded" }, { name })}</Text>
      )}
      {body}
    </View>
  );
}
