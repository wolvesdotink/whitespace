import type { MessageLine } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import type { AccountApi, Story } from "../session/controller";
import { dateOf } from "../statements/sentences";
import { type NameOf, shownName } from "./group";
import { LinePhoto, UploadState } from "./MessagePhoto";
import type { ConversationStore, OverState, ThreadLine, Upload } from "./store";

/** Whose lines they are, and what the people in them are called. */
export type Among = {
  readonly own: string;
  readonly nameOf: NameOf;
  /** The other person of a direct chat, or `null` in a group. */
  readonly other: string | null;
  /** Who started the group. */
  readonly founder: string | null;
};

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
  stuck: "messages.over.behind",
  restored: "messages.over.restored",
} as const satisfies Record<Exclude<OverState, "asking">, MessageId>;

/** Why a group is over on this device. */
export const GROUP_OVER = {
  left: "messages.group.over.left",
  gone: "messages.group.over.gone",
  behind: "messages.group.over.behind",
  refused: "messages.group.over.refused",
  ended: "messages.group.over.ended",
  stuck: "messages.group.over.behind",
  restored: "messages.group.over.restored",
  asking: "messages.group.over.asking",
} as const satisfies Record<OverState, MessageId>;

/** Those of a group, which name nobody. */
const GROUP_OWN = {
  ...OWN,
  refused: "messages.group.refused",
  late: "messages.group.late",
} as const satisfies Record<Written["state"], MessageId>;

/** Those of a photo that never got to the storage: its message went nowhere. */
const PHOTO_OWN = {
  ...OWN,
  refused: "messages.photo.refused",
  late: "messages.photo.late",
} as const satisfies Record<Written["state"], MessageId>;

/** The same in a group. */
const GROUP_PHOTO_OWN = {
  ...OWN,
  refused: "messages.group.photo.refused",
  late: "messages.group.photo.late",
} as const satisfies Record<Written["state"], MessageId>;

/** What stands under a message, and whose name is in it. */
export function stateOf(line: Written, { own, other }: Among) {
  if (line.account !== own) return { id: "messages.line.received", whose: line.account } as const;
  const nowhere = line.photo?.locations.length === 0;
  const direct = nowhere ? PHOTO_OWN : OWN;
  const group = nowhere ? GROUP_PHOTO_OWN : GROUP_OWN;
  return { id: (other === null ? group : direct)[line.state], whose: other ?? own } as const;
}

/** A sentence about what an account did, or what happened to it. */
type Said = { readonly id: MessageId; readonly whose: string };

/** What a change of the devices means for the person, by whose they are. */
function changeMessages({ added, removed, came, went }: Changed, among: Among): Said[] {
  const { own, other } = among;
  const [isNew, isGone] = other === null ? [came, went] : [[], []];
  const of = (devices: Changed["added"], but: readonly string[]) => {
    const accounts = new Set(devices.map(({ account }) => account));
    return [...accounts].filter((account) => !but.includes(account));
  };
  const say = (id: MessageId) => (whose: string) => ({ id, whose });
  const device = (mine: MessageId, theirs: MessageId) => (whose: string) =>
    say(whose === own ? mine : theirs)(whose);
  return [
    ...isNew.map(say("messages.group.came")),
    ...of(added, isNew).map(device("messages.devices.ownAdded", "messages.devices.added")),
    ...isGone.map(say("messages.group.went")),
    ...of(removed, isGone).map(device("messages.devices.ownRemoved", "messages.devices.removed")),
  ];
}

/** What an event says. */
function eventMessages(line: Exclude<ThreadLine, { kind: "message" }>, among: Among): Said[] {
  const { own, other, founder } = among;
  switch (line.kind) {
    case "devices":
      return changeMessages(line, among);
    case "hidden":
      return [{ id: "messages.group.hidden", whose: line.account }];
    case "name": {
      const whose = founder ?? "";
      return [{ id: whose === own ? "messages.group.ownNamed" : "messages.group.named", whose }];
    }
    case "goesOn": {
      const id = line.restored ? "messages.goesOnRestored" : "messages.goesOn";
      const said: Said = { id, whose: own };
      if (line.without === null) return [said];
      return [said, { id: "messages.goesOnWithout", whose: line.without }];
    }
    case "moved":
      return [{ id: "messages.moved", whose: own }];
    case "over":
      return [{ id: (other === null ? GROUP_OVER : OVER)[line.state], whose: other ?? own }];
  }
}

/**
 * That a message answers a story, with the story while it shows: its text, or
 * the description of its photo. The photo itself does not load here, since that
 * request would name the story. The story of whoever wrote the line does not
 * count: a changed client can name any.
 */
function Answered({
  line: { account, replyTo },
  among: { own, nameOf },
  stories,
}: {
  line: Written;
  among: Among;
  stories: readonly Story[];
}) {
  const intl = useIntl();
  if (replyTo === null || "id" in replyTo) return null;
  const story = stories.find((one) => one.id === replyTo.story && one.account !== account);
  if (story === undefined) {
    return (
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "messages.story" })}
      </Text>
    );
  }
  const { content } = story;
  const whose = story.account === own ? "messages.storyYours" : "messages.storyTheirs";
  return (
    <View testID="answered-story">
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: whose }, { name: nameOf(story.account) })}
      </Text>
      <Text variant="caption" tone="muted" numberOfLines={3}>
        {wordsOf(content, intl)}
      </Text>
    </View>
  );
}

/** What names a story in a line: its text, or the description of its photo or video. */
function wordsOf(content: Story["content"], intl: IntlShape): string {
  if (content.kind === "text") return content.text;
  const photo = content.kind === "image";
  const { altText } = photo ? content.image : content.recording;
  if (altText === "") {
    const none = photo ? "timeline.imageWithoutAlt" : "recording.videoWithoutAlt";
    return intl.formatMessage({ id: none });
  }
  const id = photo ? "messages.photoOf" : "messages.storyVideoOf";
  return intl.formatMessage({ id }, { description: isolate(altText) });
}

/** One line of a conversation: a message with whose it is, when it came and what became of it, or an event. */
export function LineView({
  api,
  store,
  line,
  among,
  front,
  upload,
  stories,
}: {
  api: AccountApi;
  store: ConversationStore;
  line: ThreadLine;
  among: Among;
  /** Whether the page shows, so that its photos load. */
  front: boolean;
  upload: Upload | undefined;
  stories: readonly Story[];
}) {
  const intl = useIntl();
  const { own, nameOf } = among;
  if (line.kind === "message") {
    const { id, whose } = stateOf(line, among);
    return (
      <View
        role="listitem"
        testID="message"
        style={{
          alignSelf: line.account === own ? "flex-end" : "flex-start",
          maxWidth: "85%",
          ...(line.picture !== undefined && { width: "85%" }),
        }}
      >
        <Panel gap="xs" padding="lg">
          <Answered line={line} among={among} stories={stories} />
          {line.picture !== undefined && (
            <LinePhoto api={api} picture={line.picture} front={front} />
          )}
          {line.photo !== undefined && line.picture === undefined && (
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "messages.photo.notHere" })}
            </Text>
          )}
          {line.text !== "" && (
            // A screen reader reads the words of a photo as its name.
            <Text
              tone={line.text === null ? "muted" : "default"}
              aria-hidden={line.picture !== undefined}
            >
              {line.text ?? intl.formatMessage({ id: "messages.unreadable" })}
            </Text>
          )}
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id }, { name: nameOf(whose), date: dateOf(line.at) })}
          </Text>
          <UploadState line={line} upload={upload} store={store} />
        </Panel>
      </View>
    );
  }
  const group = line.kind === "name" ? isolate(shownName(line.name)) : "";
  return (
    <View role="listitem" testID={line.kind}>
      {eventMessages(line, among).map(({ id, whose }) => (
        <Text key={`${id}-${whose}`} variant="caption" tone="muted" align="center">
          {intl.formatMessage({ id }, { name: nameOf(whose), group })}
        </Text>
      ))}
    </View>
  );
}
