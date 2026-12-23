import type { MessageLine } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { dateOf } from "../statements/sentences";
import type { OverState, ThreadLine } from "./store";

type Written = Extract<MessageLine, { kind: "message" }>;
type Changed = Extract<MessageLine, { kind: "devices" }>;

/** Under a message of this account: `sent` says that Whitespace took it, and no more. */
const OWN = {
  received: "messages.line.sent",
  waiting: "messages.line.waiting",
  sent: "messages.line.sent",
  refused: "messages.line.refused",
  late: "messages.line.late",
} as const satisfies Record<Written["state"], MessageId>;

const OVER = {
  left: "messages.over.left",
  gone: "messages.over.gone",
  behind: "messages.over.behind",
  refused: "messages.over.refused",
  ended: "messages.over.stopped",
  stuck: "messages.over.stopped",
} as const satisfies Record<OverState, MessageId>;

export function stateMessage(line: Written, own: string): MessageId {
  return line.account === own ? OWN[line.state] : "messages.line.received";
}

/** What a change of the devices means for the person, by whose they are. */
function changeMessages({ added, removed }: Changed, own: string): MessageId[] {
  const mine = ({ account }: { account: string }) => account === own;
  const theirs = ({ account }: { account: string }) => account !== own;
  return [
    ...(added.some(mine) ? (["messages.devices.ownAdded"] as const) : []),
    ...(added.some(theirs) ? (["messages.devices.added"] as const) : []),
    ...(removed.some(mine) ? (["messages.devices.ownRemoved"] as const) : []),
    ...(removed.some(theirs) ? (["messages.devices.removed"] as const) : []),
  ];
}

/** One line of a conversation: a message with whose it is, when it came and what became of it, or an event. */
export function LineView({ line, own, name }: { line: ThreadLine; own: string; name: string }) {
  const intl = useIntl();
  if (line.kind === "message") {
    return (
      <View
        role="listitem"
        testID="message"
        style={{ alignSelf: line.account === own ? "flex-end" : "flex-start", maxWidth: "85%" }}
      >
        <Panel gap="xs" padding="lg">
          <Text tone={line.text === null ? "muted" : "default"}>
            {line.text ?? intl.formatMessage({ id: "messages.unreadable" })}
          </Text>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: stateMessage(line, own) }, { name, date: dateOf(line.at) })}
          </Text>
        </Panel>
      </View>
    );
  }
  const said = line.kind === "over" ? [OVER[line.state]] : changeMessages(line, own);
  return (
    <View role="listitem" testID={line.kind}>
      {said.map((id) => (
        <Text key={id} variant="caption" tone="muted" align="center">
          {intl.formatMessage({ id }, { name })}
        </Text>
      ))}
    </View>
  );
}
