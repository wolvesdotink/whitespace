import type { MessageId } from "@whitespace/i18n";
import { IconButton, Text } from "@whitespace/ui";
import { useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { handOver } from "../organisations/CopyButton";
import { commentsHref, pageHref } from "../people/routes";
import { isClosedToVisitors } from "../report/openReport";
import { webAddress } from "./webAddress";

/** Opens the system's share sheet, or copies the address where there is none. Resolves what to say. */
async function share(address: string): Promise<MessageId | null> {
  if (Platform.OS === "web" && "share" in navigator) {
    try {
      await navigator.share({ url: address });
      return null;
    } catch (error) {
      // Closing the sheet is no failure. Anything else leaves copying.
      if (error instanceof Error && error.name === "AbortError") return null;
    }
  }
  return handOver(address);
}

/**
 * Shares the web address of a post or of an account's page. The first press
 * asks the hub whether everybody can open it. If not, or without an answer,
 * the button says so and only the next press shares.
 */
export function ShareButton(content: { post: string } | { handle: string }) {
  const intl = useIntl();
  const [said, setSaid] = useState<MessageId | null>(null);
  const stage = useRef<"new" | "asking" | "asked">("new");
  const post = "post" in content;
  const address = webAddress(post ? commentsHref(content.post) : pageHref(content.handle));
  if (address === null) return null;
  const press = async () => {
    if (stage.current === "asking") return;
    // Emptied first, or a second copy would change nothing to announce.
    setSaid(null);
    if (stage.current === "new") {
      stage.current = "asking";
      const closed = await isClosedToVisitors(content);
      stage.current = "asked";
      if (closed !== false) return setSaid(closed ? "share.closed" : "share.unchecked");
    }
    setSaid(await share(address));
  };
  return (
    <>
      <IconButton
        testID="share"
        icon="share"
        label={intl.formatMessage({ id: post ? "share.post" : "share.page" })}
        onPress={() => void press()}
      />
      <View aria-live="polite" style={said === null ? { position: "absolute" } : { width: "100%" }}>
        {said !== null && (
          <Text variant="caption" selectable testID="share-said">
            {intl.formatMessage({ id: said })}
            {said === "organisation.copyFailed" && ` ${address}`}
          </Text>
        )}
      </View>
    </>
  );
}
