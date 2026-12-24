import { Checkbox, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";
import { BlockControl } from "../people/BlockControl";
import { StateNotice, useStateOf } from "../people/FollowControl";
import { nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import { ReportScreen } from "../report/ReportScreen";
import type { AccountApi, PublicProfile } from "../session/controller";
import { problemOfThrown } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { Thread, ThreadLine } from "./store";
import { OpeningState, useConversations } from "./useConversations";

/** How many lines of the conversation it looks through at first, and how many more each time. */
const LINES = 50;
/** How many messages one report takes (moderation protocol section 1.3). */
const MOST = 20;

type Message = Extract<ThreadLine, { kind: "message" }>;

/**
 * The form that reports messages that `account` sent: it lists them to choose
 * from, and says what leaves the device and what the other person can guess.
 * The report holds the chosen messages and nothing else of the conversation.
 */
export function ReportMessagesScreen({ api, account }: { api: AccountApi; account: string }) {
  const intl = useIntl();
  const leave = useLeave(`/conversation/${account}`);
  const { store, phase, people } = useConversations(api, account);
  const [most, setMost] = useState(LINES);
  const [thread, setThread] = useState<Thread | null>(null);
  const [chosen, setChosen] = useState<readonly Message[]>([]);
  // Not with each new message: the list would move under the person's hand.
  useEffect(() => {
    if (phase !== "ready") return;
    let live = true;
    store.read(account, most).then(
      (read) => live && setThread(read),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [store, account, phase, most]);
  const byline = people.get(account);

  if (phase !== "ready" || byline === undefined || thread === null) {
    return (
      <ActionScreen testID="report" back={leave}>
        <OpeningState store={store} phase={phase === "ready" ? "loading" : phase} problem={null} />
      </ActionScreen>
    );
  }
  const name = isolate(nameOf(byline, intl));
  const conversation = chosen[0]?.conversation ?? null;
  return (
    <ReportScreen
      subject={{ kind: "messages", account, conversation }}
      lostWords="report.messagesLost"
      onLeave={leave}
      api={{
        reportPost: async (report) => {
          const numbers = chosen.map((message) => message.number).sort((a, b) => a - b);
          try {
            const messages =
              conversation === null ? null : await store.reported(conversation, numbers);
            return messages === null
              ? { ok: false, problem: { kind: "report_field", field: "messages" } }
              : await api.reportPost({ ...report, messages });
          } catch (error) {
            // The device's store can fail to read.
            return { ok: false, problem: problemOfThrown(error) };
          }
        },
      }}
      choose={({ sending, changed }) => (
        <>
          <Text>{intl.formatMessage({ id: "report.messagesWhat" })}</Text>
          <Text>{intl.formatMessage({ id: "report.messagesGuess" }, { name })}</Text>
          <MessageChoice
            sent={thread.lines.flatMap((line) =>
              line.kind === "message" && line.account === account ? line : [],
            )}
            chosen={chosen}
            onChoose={(next) => {
              setChosen(next);
              changed();
            }}
            name={name}
            disabled={sending}
          />
          {thread.earlier && (
            <PillButton
              label={intl.formatMessage({ id: "messages.earlier" })}
              disabled={sending}
              onPress={() => setMost(most + LINES)}
            />
          )}
        </>
      )}
      after={byline.kind === "profile" && <BlockOffer api={api} profile={byline.profile} />}
    />
  );
}

/** The messages that the other person `sent`, of which one conversation's go in a report. */
function MessageChoice({
  sent,
  chosen,
  onChoose,
  name,
  disabled,
}: {
  sent: readonly Message[];
  chosen: readonly Message[];
  onChoose: (chosen: readonly Message[]) => void;
  name: string;
  disabled: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  // The hub takes a message only with what proves that it was sent.
  const offered = sent.filter(({ text, evidence }) => text !== null && evidence != null);
  const words = ({ text, photo }: Message) => {
    if (photo === undefined) return isolate(text ?? "");
    return text
      ? intl.formatMessage({ id: "messages.photoOf" }, { description: isolate(text) })
      : intl.formatMessage({ id: "timeline.imageWithoutAlt" });
  };
  const full = chosen.length >= MOST;
  const conversation = chosen[0]?.conversation;
  const elsewhere = ({ conversation: other }: Message) =>
    conversation !== undefined && other !== conversation;
  const other = offered.some(elsewhere);
  const question = intl.formatMessage({ id: "report.messagesQuestion" });
  return (
    <View
      role="group"
      aria-label={question}
      testID="report-messages"
      style={{ gap: theme.space.sm }}
    >
      <Text variant="label">{question}</Text>
      {offered.length === 0 ? (
        <Text>{intl.formatMessage({ id: "report.messagesNone" }, { name })}</Text>
      ) : (
        <Text tone="muted">
          {intl.formatMessage({ id: "report.messagesMost" }, { most: MOST })}
        </Text>
      )}
      {offered.map((message) => {
        const checked = chosen.some(({ key }) => key === message.key);
        return (
          <Checkbox
            key={message.key}
            testID="report-message"
            label={intl.formatMessage(
              { id: "report.message" },
              { date: dateOf(message.at), text: words(message) },
            )}
            checked={checked}
            disabled={disabled || (!checked && (full || elsewhere(message)))}
            onChange={(on) =>
              onChoose(on ? [...chosen, message] : chosen.filter(({ key }) => key !== message.key))
            }
          />
        );
      })}
      {/* Why the other boxes turned off. Always there, so that a screen reader hears it change. */}
      <View
        testID="report-messages-why"
        aria-live="polite"
        style={full || other ? { gap: theme.space.sm } : { position: "absolute" }}
      >
        {other && <Text>{intl.formatMessage({ id: "report.messagesOther" }, { name })}</Text>}
        {full && <Text>{intl.formatMessage({ id: "report.messagesFull" }, { most: MOST })}</Text>}
      </View>
      {offered.length < sent.length && (
        <Text tone="muted">{intl.formatMessage({ id: "report.messagesUnproven" }, { name })}</Text>
      )}
    </View>
  );
}

/** The way to block who sent the messages, once the hub has the report. */
function BlockOffer({ api, profile }: { api: AccountApi; profile: PublicProfile }) {
  const intl = useIntl();
  const { blockStore } = storesFor(api);
  const { account, handle } = profile;
  const block = useStateOf(blockStore, account);
  const name = nameOf({ kind: "profile", profile }, intl);
  return (
    <>
      {block.kind === "ready" && !block.on && (
        <Text>{intl.formatMessage({ id: "report.messagesBlock" }, { name: isolate(name) })}</Text>
      )}
      <BlockControl store={blockStore} account={account} handle={handle} name={name} api={api} />
      <StateNotice store={blockStore} account={account} />
    </>
  );
}
