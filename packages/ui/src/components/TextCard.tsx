import type { ReactNode } from "react";
import { Pressable, View } from "react-native";
import { excerptOf, graphemes } from "../text";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { TEXT_POST_LAYOUT } from "../tokens/media";
import { Panel } from "./Panel";
import { Text } from "./Text";

export type TextPostLayout = "display" | "body" | "article";

/**
 * Picks the layout of a text post by its length. The thresholds are in
 * `TEXT_POST_LAYOUT`. A post with a title is always an article.
 */
export function textPostLayout(text: string, title?: string): TextPostLayout {
  if (title !== undefined && title.trim() !== "") return "article";
  const length = graphemes(text.trim()).length;
  if (length <= TEXT_POST_LAYOUT.displayMax) return "display";
  if (length <= TEXT_POST_LAYOUT.bodyMax) return "body";
  return "article";
}

export type TextCardProps = {
  text: string;
  /** A title turns the post into an article card. */
  title?: string;
  /** Content above the text, such as the author. */
  header?: ReactNode;
  /**
   * The control under an article's excerpt. The label is already translated.
   * Without `expanded` it is a link that opens the full text elsewhere. With
   * `expanded` it is a button that shows the full text in place: the caller
   * keeps the state, flips it in `onPress` and passes a label that fits it,
   * such as "Read more" or "Show less".
   */
  readMore?: { label: string; onPress: () => void; expanded?: boolean };
  testID?: string;
};

/**
 * A text post on a panel, laid out by length. Short text is set large in
 * display type, longer text in body type, and long text or text with a title
 * becomes an article card with an excerpt.
 */
export function TextCard({ text, title, header, readMore, testID }: TextCardProps) {
  const layout = textPostLayout(text, title);
  const full = readMore?.expanded === true;
  return (
    <Panel gap="md" {...(testID !== undefined && { testID })}>
      {header}
      {layout === "display" && <Text variant="display">{text}</Text>}
      {layout === "body" && <Text variant="body">{text}</Text>}
      {layout === "article" && (
        <>
          {title !== undefined && title.trim() !== "" && (
            <Text variant="title" role="heading">
              {title}
            </Text>
          )}
          <Text variant="body" tone={title === undefined ? "default" : "muted"}>
            {full ? text.trim() : excerptOf(text, TEXT_POST_LAYOUT.excerptLength)}
          </Text>
          {readMore !== undefined && <ReadMore {...readMore} />}
        </>
      )}
    </Panel>
  );
}

function ReadMore({
  label,
  onPress,
  expanded,
}: {
  label: string;
  onPress: () => void;
  expanded?: boolean;
}) {
  const theme = useTheme();
  const surface = useSurface();
  return (
    <Pressable
      {...(expanded === undefined
        ? { role: "link" as const }
        : { role: "button" as const, "aria-expanded": expanded })}
      onPress={onPress}
      style={({ pressed }) => ({
        alignSelf: "flex-start",
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        justifyContent: "center",
        paddingHorizontal: theme.space.md,
        marginHorizontal: -theme.space.md,
        borderRadius: theme.radius.pill,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      <View style={{ flexShrink: 1 }}>
        <Text variant="label">{label}</Text>
      </View>
    </Pressable>
  );
}
