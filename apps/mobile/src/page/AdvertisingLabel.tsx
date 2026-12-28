import { linkPressable, Text, useSurface, useTheme } from "@whitespace/ui";
import type { ReactElement } from "react";
import { Pressable, View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPageHref } from "../organisations/routes";

/**
 * The line above a post or a story that says it is advertising, one link to the
 * page of `payer`, the organisation it names, if it names one.
 */
export function AdvertisingLabel({
  text,
  payer,
  testID,
}: {
  text: string;
  payer: string | undefined;
  testID: string;
}) {
  const label = (
    <Text variant="label" testID={testID}>
      {text}
    </Text>
  );
  return payer === undefined ? label : <PayerLink payer={payer}>{label}</PayerLink>;
}

function PayerLink({ payer, children }: { payer: string; children: ReactElement }) {
  const theme = useTheme();
  const surface = useSurface();
  const linkTo = useLinkTo();
  return (
    <View style={{ flexDirection: "row" }}>
      <Pressable
        {...linkPressable(linkTo(organisationPageHref(payer)))}
        style={({ pressed }) => ({
          flexShrink: 1,
          minWidth: 0,
          minHeight: theme.touch.min,
          justifyContent: "center",
          borderRadius: theme.radius.pill,
          backgroundColor: pressed ? surface.pressed : undefined,
        })}
      >
        {children}
      </Pressable>
    </View>
  );
}
