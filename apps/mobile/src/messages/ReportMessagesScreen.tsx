import type { MessageId } from "@whitespace/i18n";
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
import { keptReport } from "../report/report";
import type { AccountApi, PublicProfile } from "../session/controller";
import { problemOfThrown } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { type NameOf, namesIn } from "./group";
import type { Thread, ThreadLine } from "./store";
import { OpeningState, useConversations } from "./useConversations";

/** How many lines of the conversation it looks through at first, and how many more each time. */
const LINES = 50;
/** How many messages one report takes (moderation protocol section 1.3). */
const MOST = 20;

type Message = Extract<ThreadLine, { kind: "message" }>;

/** The sentences about the one other person of a direct chat. */
const DIRECT = {
  guess: "report.messagesGuess",
  message: "report.message",
  elsewhere: "report.messagesOther",
  unproven: "report.messagesUnproven",
  block: "report.messagesBlock",
} as const satisfies Record<string, MessageId>;

/** Those of a group, where a message stands with who sent it. */
const GROUP = {
  guess: "report.groupGuess",
  message: "report.groupMessage",
  elsewhere: "report.groupOther",
  unproven: "report.groupUnproven",
  block: "report.groupBlock",
} as const satisfies Record<keyof typeof DIRECT, MessageId>;

/**
 * The form that reports messages of `place`, a group or, with their account as
 * `other`, one person: it lists them to choose from, and says what leaves the
 * device and what who sent them can guess. The report holds the chosen
 * messages, all of one person, and nothing else of the conversation.
 */
export function ReportMessagesScreen({
  api,
  place: asked,
  other,
}: {
  api: AccountApi;
  place: string;
  other: string | null;
}) {
  const intl = useIntl();
  const leave = useLeave(other === null ? `/group/${asked}` : `/conversation/${asked}`);
  const { store, phase, people } = useConversations(api, other);
  const place = other === null ? store.goesOnIn(asked) : asked;
  const [most, setMost] = useState(LINES);
  const [thread, setThread] = useState<Thread | null>(null);
  const [chosen, setChosen] = useState<readonly Message[]>([]);
  // Not with each new message: the list would move under the person's hand.
  useEffect(() => {
    if (phase !== "ready") return;
    let live = true;
    store.read(place, most).then(
      (read) => live && setThread(read),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [store, place, phase, most]);

  if (phase !== "ready" || thread === null) {
    return (
      <ActionScreen testID="report" back={leave}>
        <OpeningState store={store} phase={phase === "ready" ? "loading" : phase} problem={null} />
      </ActionScreen>
    );
  }
  const there = other === null ? store.namedIn(place, thread.lines) : undefined;
  const nameOf = namesIn(people, intl, there);
  const words = other === null ? GROUP : DIRECT;
  const name = other === null ? "" : nameOf(other);
  const { account = null, conversation = null } = chosen[0] ?? {};
  const byline = people.get(account ?? "");
  return (
    <ReportScreen
      subject={{ kind: "messages", account, conversation }}
      kept={keptReport(api, `messages:${asked}`)}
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
          <Text>{intl.formatMessage({ id: words.guess }, { name })}</Text>
          <MessageChoice
            sent={thread.lines.flatMap((line) =>
              line.kind === "message" && line.account !== api.account ? line : [],
            )}
            chosen={chosen}
            onChoose={(next) => {
              setChosen(next);
              changed();
            }}
            words={words}
            name={name}
            nameOf={nameOf}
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
      after={
        byline?.kind === "profile" && (
          <BlockOffer api={api} profile={byline.profile} words={words.block} />
        )
      }
    />
  );
}

/** The messages that others `sent`, of which those of one person in one conversation go in a report. */
function MessageChoice({
  sent,
  chosen,
  onChoose,
  words,
  name,
  nameOf,
  disabled,
}: {
  sent: readonly Message[];
  chosen: readonly Message[];
  onChoose: (chosen: readonly Message[]) => void;
  words: typeof DIRECT | typeof GROUP;
  /** The other person of a direct chat. In a group no sentence here needs one. */
  name: string;
  nameOf: NameOf;
  disabled: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  // The hub takes a message only with what proves that it was sent.
  const offered = sent.filter(({ text, evidence }) => text !== null && evidence != null);
  const heard = ({ text, photo }: Message) => {
    if (photo === undefined) return isolate(text ?? "");
    return text
      ? intl.formatMessage({ id: "messages.photoOf" }, { description: isolate(text) })
      : intl.formatMessage({ id: "timeline.imageWithoutAlt" });
  };
  const full = chosen.length >= MOST;
  const [first] = chosen;
  const elsewhere = ({ account, conversation }: Message) =>
    first !== undefined && (account !== first.account || conversation !== first.conversation);
  const others = offered.some(elsewhere);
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
        <Text>{intl.formatMessage({ id: "report.messagesNone" })}</Text>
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
              { id: words.message },
              { name: nameOf(message.account), date: dateOf(message.at), text: heard(message) },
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
        style={full || others ? { gap: theme.space.sm } : { position: "absolute" }}
      >
        {others && <Text>{intl.formatMessage({ id: words.elsewhere }, { name })}</Text>}
        {full && <Text>{intl.formatMessage({ id: "report.messagesFull" }, { most: MOST })}</Text>}
      </View>
      {offered.length < sent.length && (
        <Text tone="muted">{intl.formatMessage({ id: words.unproven }, { name })}</Text>
      )}
    </View>
  );
}

/** The way to block who sent the messages, once the hub has the report. */
function BlockOffer({
  api,
  profile,
  words,
}: {
  api: AccountApi;
  profile: PublicProfile;
  words: MessageId;
}) {
  const intl = useIntl();
  const { blockStore } = storesFor(api);
  const { account, handle } = profile;
  const block = useStateOf(blockStore, account);
  const name = nameOf({ kind: "profile", profile }, intl);
  return (
    <>
      {block.kind === "ready" && !block.on && (
        <Text>{intl.formatMessage({ id: words }, { name: isolate(name) })}</Text>
      )}
      <BlockControl store={blockStore} account={account} handle={handle} name={name} api={api} />
      <StateNotice store={blockStore} account={account} />
    </>
  );
}
