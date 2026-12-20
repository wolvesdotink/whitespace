import { SurfaceProvider, Text, textPostLayout, useTheme } from "@whitespace/ui";
import { useRef } from "react";
import { Pressable, ScrollView, View } from "react-native";

/**
 * One story in the 9:16 frame, its text in the layout a text post of its
 * length gets: the viewer shows each story in it, and the story writer its
 * preview. It fills the height its parent gives it. A long text scrolls
 * inside the frame. With `onStep`, a tap on the end half goes on, on the
 * start half back; the viewer's buttons do the same for a keyboard and a
 * screen reader, so the frame is no control of its own.
 */
export function StoryFrame({
  text,
  caption,
  label,
  onStep,
  testID = "story",
}: {
  text: string;
  caption: string;
  label: string;
  onStep?: (step: 1 | -1) => void;
  testID?: string;
}) {
  const theme = useTheme();
  const width = useRef(0);
  const layout = textPostLayout(text);
  return (
    <View style={{ flex: 1, alignItems: "center", paddingBottom: theme.space.sm }}>
      <View
        role="region"
        aria-label={label}
        testID={testID}
        style={{
          height: "100%",
          maxWidth: "100%",
          aspectRatio: 9 / 16,
          backgroundColor: theme.colors.panel,
          borderRadius: theme.radius.panel,
          overflow: "hidden",
        }}
        onLayout={(event) => {
          width.current = event.nativeEvent.layout.width;
        }}
      >
        <SurfaceProvider surface="panel">
          <ScrollView contentContainerStyle={{ flexGrow: 1 }}>
            <Pressable
              accessible={false}
              focusable={false}
              onPress={(event) => {
                const start = event.nativeEvent.locationX < width.current / 2;
                onStep?.(start === (theme.direction === "rtl") ? 1 : -1);
              }}
              style={{
                flexGrow: 1,
                justifyContent: "center",
                gap: theme.space.md,
                padding: theme.space.xl,
              }}
            >
              <Text variant="caption" tone="muted">
                {caption}
              </Text>
              <Text variant={layout === "display" ? "display" : "body"}>{text}</Text>
            </Pressable>
          </ScrollView>
        </SurfaceProvider>
      </View>
    </View>
  );
}
