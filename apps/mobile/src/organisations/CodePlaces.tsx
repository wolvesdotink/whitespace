import { Text, useTheme } from "@whitespace/ui";
import { type ReactNode, useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import type { WebsiteCode } from "./api";
import { CopyButton } from "./CopyButton";

/** Which code to put where on a website. It takes focus: it shows because the person asked for it. */
export function CodePlaces({
  proof: { file, record, code },
  children,
}: {
  proof: Omit<WebsiteCode, "website">;
  /** What to read first. */
  children?: ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const start = useRef<FocusTarget>(null);
  useEffect(() => focus(start.current), []);
  return (
    <View style={{ gap: theme.space.md }} testID="website-code">
      <View ref={start} tabIndex={-1} style={{ gap: theme.space.md }}>
        {children}
        <Text>{intl.formatMessage({ id: "organisation.putCode" })}</Text>
      </View>
      <Text selectable>{code}</Text>
      <CopyButton text={code} copy="organisation.copyCode" share="organisation.shareCode" />
      <Text>{intl.formatMessage({ id: "organisation.putFile" })}</Text>
      <Text selectable>{file}</Text>
      <CopyButton text={file} copy="organisation.copyFile" share="organisation.shareFile" />
      <Text>{intl.formatMessage({ id: "organisation.putRecord" })}</Text>
      <Text selectable>{record}</Text>
      <CopyButton text={record} copy="organisation.copyRecord" share="organisation.shareRecord" />
    </View>
  );
}
