import type { StoryWords } from "@whitespace/crypto";
import { TextField, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choice } from "../components/Choice";
import { wordsRoomOf } from "../compose/rules";

const PLACES = ["top", "middle", "bottom"] as const;

/**
 * The words the person lays over the photo or the video of a story, and once
 * there are some, where they lie. `refused` is why the client core or the hub
 * did not take them, as the person reads it.
 */
export function WordsField({
  words: { place, text },
  editable,
  refused,
  onText,
  onPlace,
}: {
  words: StoryWords;
  editable: boolean;
  refused: string | null;
  onText: (text: string) => void;
  onPlace: (place: StoryWords["place"]) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const room = wordsRoomOf(text);
  const error =
    refused ??
    (room.kind === "over"
      ? intl.formatMessage({ id: "storyWriter.words.over" }, { over: room.over })
      : undefined);
  const nameOf = (of: StoryWords["place"]) => intl.formatMessage({ id: `storyWriter.words.${of}` });
  return (
    <View style={{ gap: theme.space.sm }}>
      <TextField
        testID="story-words"
        label={intl.formatMessage({ id: "storyWriter.words.label" })}
        hint={
          room.kind === "left"
            ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
            : intl.formatMessage({ id: "storyWriter.words.hint" })
        }
        value={text}
        onChangeText={onText}
        multiline
        disabled={!editable}
        {...(error !== undefined && { error })}
      />
      {room.kind !== "empty" && (
        <Choice
          testID="story-words-places"
          chosen={intl.formatMessage({ id: "storyWriter.words.place" }, { place: nameOf(place) })}
          change={intl.formatMessage({ id: "storyWriter.words.change" })}
          choices={PLACES.map((key) => ({ key, label: nameOf(key) }))}
          editable={editable}
          onChoose={onPlace}
        />
      )}
    </View>
  );
}
