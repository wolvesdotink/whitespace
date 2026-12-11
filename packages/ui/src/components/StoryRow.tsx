import { FlatList } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import { StoryRing, type StoryState } from "./StoryRing";

export type StoryRowItem = {
  /** A stable key, such as the account id. */
  key: string;
  name: string;
  uri?: string;
  /** Whether this phone has opened the account's current stories. */
  opened: boolean;
  /** What screen readers announce, already translated. See `StoryRing`. */
  label: string;
};

export type OwnStory = {
  /** The text under the preview, such as "Your story", already translated. */
  name: string;
  uri?: string;
  /** The state of your own story, or `none` when you have no live story. */
  state: StoryState;
  /** What screen readers announce, already translated, such as "Add to your story". */
  label: string;
  onPress: () => void;
};

export type StoryRowProps = {
  /**
   * The previews, in the order to show them. The row does not sort: the
   * order comes from the rule in docs/PLAN.md, applied before this point.
   */
  items: readonly StoryRowItem[];
  onOpen: (key: string) => void;
  /** "Your story", shown first as the way to add one. */
  own?: OwnStory;
  /** Names the row for screen readers, already translated. */
  label: string;
  testID?: string;
};

type Entry = { kind: "own"; own: OwnStory } | { kind: "item"; item: StoryRowItem };

const OWN_KEY = "own";

/** A row of story previews that scrolls sideways. */
export function StoryRow({ items, onOpen, own, label, testID }: StoryRowProps) {
  const theme = useTheme();
  const entries: Entry[] = [
    ...(own === undefined ? [] : [{ kind: "own", own } as const]),
    ...items.map((item) => ({ kind: "item", item }) as const),
  ];
  return (
    <FlatList
      testID={testID}
      horizontal
      role="list"
      aria-label={label}
      data={entries}
      keyExtractor={(entry) => (entry.kind === "own" ? OWN_KEY : `story-${entry.item.key}`)}
      showsHorizontalScrollIndicator={false}
      contentContainerStyle={{
        // The first thumbnail lines up with the logo above it.
        paddingHorizontal: theme.space.sm,
        gap: theme.space.xs,
      }}
      renderItem={({ item: entry }) =>
        entry.kind === "own" ? (
          <StoryRing
            testID="story-own"
            name={entry.own.name}
            // Initials of "Your story" would mean nothing. If your photo
            // fails to load, the tile shows a person icon instead.
            avatarName=""
            {...(entry.own.uri !== undefined && { uri: entry.own.uri })}
            state={entry.own.state}
            label={entry.own.label}
            onPress={entry.own.onPress}
            add
          />
        ) : (
          <StoryRing
            testID={`story-${entry.item.key}`}
            name={entry.item.name}
            {...(entry.item.uri !== undefined && { uri: entry.item.uri })}
            state={entry.item.opened ? "opened" : "unopened"}
            label={entry.item.label}
            onPress={() => onOpen(entry.item.key)}
          />
        )
      }
    />
  );
}
