import { ScrollView, View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import { PillButton } from "./PillButton";
import { StoryRing, type StoryState } from "./StoryRing";

export type StoryRowItem = {
  /** A stable key, such as the account id. */
  key: string;
  name: string;
  uri?: string;
  /** See `StoryRing`: without letters the preview shows a person icon. */
  avatarName?: string;
  /** Whether the person opened the newest story, which the ring shows. */
  state: StoryState;
  /** What screen readers announce, already translated. See `StoryRing`. */
  label: string;
};

export type StoryRowProps = {
  /**
   * The previews, in the order to show them. The row does not sort: the
   * order comes from the rule in docs/PLAN.md, applied before this point.
   */
  items: readonly StoryRowItem[];
  onOpen: (key: string) => void;
  /** Names the list for screen readers, already translated. */
  label: string;
  /**
   * A tile before the previews to write a story of one's own, both already
   * translated: `name` shows below its plus, short enough for one line, and
   * `label` holds it and says what the tile does.
   */
  add?: { name: string; label: string; onPress: () => void };
  /** A button after the previews that shows more of them, such as "More stories". */
  more?: { label: string; onPress: () => void; disabled: boolean };
  testID?: string;
};

/**
 * A row of story previews of one size that scrolls sideways. It is a list
 * whose previews are its items, and it takes no room without any and without
 * `add`, which is no preview and stands before the list. Each preview's ring
 * shows the state the item gives.
 */
export function StoryRow({ items, onOpen, label, add, more, testID }: StoryRowProps) {
  const theme = useTheme();
  if (items.length === 0 && add === undefined) return null;
  return (
    <ScrollView
      testID={testID}
      horizontal
      showsHorizontalScrollIndicator={false}
      // The row clips what sticks out: room for a focus ring, which moves nothing.
      style={{ margin: -theme.space.xs }}
      contentContainerStyle={{
        padding: theme.space.xs,
        gap: theme.space.xs,
        alignItems: "center",
      }}
    >
      {add !== undefined && (
        <StoryRing
          testID="story-add"
          name={add.name}
          label={add.label}
          state="none"
          add
          onPress={add.onPress}
        />
      )}
      {items.length > 0 && (
        <View role="list" aria-label={label} style={{ flexDirection: "row", gap: theme.space.xs }}>
          {items.map((item) => (
            <View key={item.key} role="listitem">
              <StoryRing
                testID={`story-${item.key}`}
                name={item.name}
                {...(item.uri !== undefined && { uri: item.uri })}
                {...(item.avatarName !== undefined && { avatarName: item.avatarName })}
                state={item.state}
                label={item.label}
                onPress={() => onOpen(item.key)}
              />
            </View>
          ))}
        </View>
      )}
      {more !== undefined && <PillButton {...more} />}
    </ScrollView>
  );
}
