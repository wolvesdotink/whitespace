import type { StoryWords } from "@whitespace/crypto";
import { Text, useTheme } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { ScrollView, useWindowDimensions, View } from "react-native";

const PLACES = { top: "flex-start", middle: "center", bottom: "flex-end" } as const;

/** The share of the picture's height the words take at most before they are shortened. */
const SHARE = 0.5;

/**
 * The words of a story over its picture or its video, at their place on a
 * dark ground, in the size of the system's text (stories protocol section
 * 7.5). Words too tall for half of the picture end after their last whole
 * line with an ellipsis, and `onCut` hears whether they do; with `whole` they
 * show in full and scroll. A tap goes through them to the picture, except on
 * the whole ones. A screen reader reads all of them either way. It fills the
 * nearest positioned parent.
 */
export function PictureWords({
  words: { place, text },
  whole = false,
  onCut,
  testID,
}: {
  words: StoryWords;
  whole?: boolean;
  onCut?: (cut: boolean) => void;
  testID?: string;
}) {
  const theme = useTheme();
  const { fontScale } = useWindowDimensions();
  const [room, setRoom] = useState<number | null>(null);
  const [tall, setTall] = useState(0);
  const line = theme.typeScale.body.lineHeight * fontScale;
  const most = room === null ? null : Math.max(1, Math.floor((room * SHARE) / line)) * line;
  const cut = most !== null && tall > most + 1;
  useEffect(() => {
    if (!whole) onCut?.(cut);
  }, [onCut, cut, whole]);
  return (
    <View
      testID={testID}
      onLayout={(event) => setRoom(event.nativeEvent.layout.height)}
      style={{
        position: "absolute",
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        padding: theme.space.md,
        justifyContent: PLACES[place],
        alignItems: "center",
        pointerEvents: whole ? "box-none" : "none",
      }}
    >
      <View
        style={{
          maxWidth: "100%",
          maxHeight: "100%",
          paddingVertical: theme.space.sm,
          paddingHorizontal: theme.space.md,
          borderRadius: theme.radius.card,
          backgroundColor: theme.colors.scrimDark,
        }}
      >
        {whole ? (
          <ScrollView style={{ flexGrow: 0 }}>
            <Text tone="onScrimDark">{text}</Text>
          </ScrollView>
        ) : (
          <>
            <View style={{ overflow: "hidden", ...(most !== null && { maxHeight: most }) }}>
              <Text
                tone="onScrimDark"
                onLayout={(event) => setTall(event.nativeEvent.layout.height)}
              >
                {text}
              </Text>
            </View>
            {cut && (
              <Text tone="onScrimDark" aria-hidden>
                …
              </Text>
            )}
          </>
        )}
      </View>
    </View>
  );
}
