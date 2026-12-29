import { useTheme } from "@whitespace/ui";
import { useMemo } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import Svg, { Path } from "react-native-svg";
import { useHiddenInSwitcher } from "../onboarding/switcher";
import type { Codes } from "./approval";

/** The light modules around the code, without which no camera finds it. */
const BORDER = 4;

/** The code of an approval, black on white in every theme, since no reader takes it the other way round. */
export function CodePicture({ codes, text }: { codes: Codes; text: string }) {
  const theme = useTheme();
  const intl = useIntl();
  useHiddenInSwitcher();
  const { side, dark } = useMemo(() => {
    const modules = codes.drawCode(text);
    const side = Math.sqrt(modules.length);
    const dark = [...modules].flatMap((module, i) =>
      module === 1 ? [`M${i % side} ${Math.floor(i / side)}h1v1h-1z`] : [],
    );
    return { side, dark: dark.join("") };
  }, [codes, text]);
  const box = side + 2 * BORDER;
  return (
    <View
      accessible
      role="img"
      aria-label={intl.formatMessage({ id: "approval.codeLabel" })}
      testID="approval-code"
      style={{
        width: "100%",
        maxWidth: 360,
        aspectRatio: 1,
        alignSelf: "center",
        overflow: "hidden",
        borderRadius: theme.radius.panel,
        backgroundColor: "#ffffff",
      }}
    >
      <Svg width="100%" height="100%" viewBox={`${-BORDER} ${-BORDER} ${box} ${box}`}>
        <Path d={dark} fill="#000000" />
      </Svg>
    </View>
  );
}
