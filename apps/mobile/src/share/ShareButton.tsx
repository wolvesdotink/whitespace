import type { MessageId } from "@whitespace/i18n";
import { IconButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { handOver } from "../organisations/CopyButton";
import { organisationPageHref } from "../organisations/routes";
import { commentsHref, pageHref, sharedStoryHref } from "../people/routes";
import { projectPageHref } from "../projects/routes";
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
  return (await handOver(address)).said;
}

type Content =
  | { post: string }
  | { story: string; account: string; inProject?: boolean }
  | { handle: string }
  | { organisation: string }
  | { project: string };

const pageOf = (content: Content) =>
  "post" in content
    ? commentsHref(content.post)
    : "story" in content
      ? sharedStoryHref(content.account, content.story, content.inProject)
      : "handle" in content
        ? pageHref(content.handle)
        : "organisation" in content
          ? organisationPageHref(content.organisation)
          : projectPageHref(content.project);

const labelOf = (content: Content): MessageId =>
  "post" in content ? "share.post" : "story" in content ? "share.story" : "share.page";

/**
 * Shares the web address of a post, of a story, of an account's page, or of a verified
 * organisation's or public project's. The first press asks the hub whether everybody can open it;
 * a story and a page of those two are always for signed-in people. If not, or without
 * an answer, the button says so and only the next press shares. Nothing is
 * shared once the button left the screen or stands for another address.
 * `onAsk` hears of each press.
 */
export function ShareButton({
  onAsk,
  variant = "plain",
  ...content
}: Content & { onAsk?: () => void; variant?: "plain" | "soft" }) {
  const address = webAddress(pageOf(content));
  return address === null ? null : (
    <AddressButton
      key={address}
      address={address}
      content={content}
      variant={variant}
      onAsk={onAsk}
    />
  );
}

function AddressButton({
  address,
  content,
  variant,
  onAsk,
}: {
  address: string;
  content: Content;
  variant: "plain" | "soft";
  onAsk: (() => void) | undefined;
}) {
  const intl = useIntl();
  const [said, setSaid] = useState<MessageId | null>(null);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const checked = useRef(false);
  const busy = useRef(false);
  const run = async (): Promise<MessageId | null> => {
    if (!checked.current) {
      const closed =
        "story" in content ||
        "organisation" in content ||
        "project" in content ||
        (await isClosedToVisitors(content, stop.signal));
      if (stop.signal.aborted) return null;
      checked.current = true;
      if (closed !== false) return closed ? "share.closed" : "share.unchecked";
    }
    return share(address);
  };
  const press = async () => {
    onAsk?.();
    if (busy.current) return;
    busy.current = true;
    // Emptied first, or a second copy would change nothing to announce.
    setSaid(null);
    setSaid(await run());
    busy.current = false;
  };
  return (
    <>
      <IconButton
        testID="share"
        icon="share"
        variant={variant}
        label={intl.formatMessage({ id: labelOf(content) })}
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
