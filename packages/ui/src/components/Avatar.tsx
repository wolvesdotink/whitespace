import { Image } from "expo-image";
import { useState } from "react";
import { View } from "react-native";
import Svg, { Text as SvgText } from "react-native-svg";
import { Icon } from "../icons/Icon";
import { partID } from "../test-id";
import { initialsOf } from "../text";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { type AvatarSize, avatarInitialsRatio } from "../tokens/scale";

/**
 * How far below the middle the initials' baseline lies, as a share of the
 * font size: half the difference of Hanken Grotesk's ascent (1.000) and
 * descent (0.303), which is also half the height of its capitals. Not
 * `alignmentBaseline`, which Firefox ignores on this text.
 */
const BASELINE_BELOW_MIDDLE = 0.3485;

export type AvatarProps = {
  /** The display name. The fallback shows its initials. */
  name: string;
  /** The image address. Leave it out when the account has no photo. */
  uri?: string;
  size?: AvatarSize;
  /**
   * Read by screen readers, already translated. Leave it out when the name
   * is shown next to the avatar, which is the usual case: the avatar is then
   * hidden from screen readers so the name is not read twice.
   */
  label?: string;
  testID?: string;
};

/**
 * An account photo: round, or a rounded square at the `story` size, as in the
 * story row. Without a photo, or when it fails to load, it shows the initials
 * of the name on a quiet fill, or a person icon when the name has no visible
 * characters.
 *
 * The initials are drawn as SVG text, so they scale with the avatar and not
 * with the system font size. They repeat the name, which screen readers get
 * in full, so a fixed size does not hide anything.
 */
export function Avatar({ name, uri, size = "small", label, testID }: AvatarProps) {
  const theme = useTheme();
  const surface = useSurface();
  const [failedUri, setFailedUri] = useState<string | null>(null);
  const diameter = theme.avatarSize[size];
  const showImage = uri !== undefined && uri !== "" && failedUri !== uri;
  const initials = initialsOf(name);
  const accessibility =
    label !== undefined
      ? ({ accessible: true, role: "img", "aria-label": label } as const)
      : ({
          accessible: false,
          "aria-hidden": true,
          importantForAccessibility: "no-hide-descendants",
        } as const);

  return (
    <View
      testID={testID}
      {...accessibility}
      style={{
        width: diameter,
        height: diameter,
        borderRadius: size === "story" ? theme.radius.thumbnail : theme.radius.pill,
        backgroundColor: surface.hairline,
        alignItems: "center",
        justifyContent: "center",
        overflow: "hidden",
      }}
    >
      {showImage ? (
        <Image
          {...partID(testID, "image")}
          source={{ uri }}
          accessible={false}
          contentFit="cover"
          onError={() => setFailedUri(uri)}
          style={{ width: diameter, height: diameter }}
        />
      ) : initials !== "" ? (
        <Svg
          {...partID(testID, "initials")}
          width={diameter}
          height={diameter}
          viewBox={`0 0 ${diameter} ${diameter}`}
        >
          <SvgText
            x={diameter / 2}
            y={diameter / 2 + diameter * avatarInitialsRatio * BASELINE_BELOW_MIDDLE}
            fill={surface.foreground}
            fontSize={diameter * avatarInitialsRatio}
            {...(theme.fontFamily !== undefined && { fontFamily: theme.fontFamily })}
            fontWeight={theme.typeScale.label.fontWeight}
            textAnchor="middle"
          >
            {initials}
          </SvgText>
        </Svg>
      ) : (
        <Icon name="user" size={size === "small" ? "small" : "medium"} decorative />
      )}
    </View>
  );
}
