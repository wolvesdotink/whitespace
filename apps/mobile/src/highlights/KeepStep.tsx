import { Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { AskedStep } from "../stories/AskedStep";

/**
 * "Keep on your profile" for one own story, after a question that says what
 * a highlight is, and then the sentence that it is one. `is` says that the
 * row holds it already.
 */
export function KeepStep({
  api,
  is = false,
  video = false,
  copied = false,
  words,
  mention = false,
  onAsk,
  keep,
}: {
  api: AccountApi;
  is?: boolean;
  /** Whether it is a video, whose sound and pictures somebody else can have rights to. */
  video?: boolean;
  /** Whether it is made of a copy on this device, which is sent again. */
  copied?: boolean;
  /** Whether words lie over its photo or video, which then stand below it. */
  words: boolean;
  mention?: boolean;
  onAsk?: () => void;
  keep: () => Promise<Outcome<null>>;
}) {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const [done, setDone] = useState(false);
  const sentence = useRef<FocusTarget>(null);
  useEffect(() => {
    if (done) refocus(sentence.current);
  }, [done]);
  if (is || done) {
    return (
      <View ref={sentence} tabIndex={-1}>
        <Text variant="caption" testID="is-highlight">
          {intl.formatMessage({ id: "highlights.is" })}
        </Text>
      </View>
    );
  }
  return (
    <AskedStep
      label={intl.formatMessage({ id: "highlights.keep" })}
      question={[
        intl.formatMessage({ id: "highlights.keepConfirm" }),
        ...(video ? [intl.formatMessage({ id: "highlights.keepRights" })] : []),
        ...(video && copied ? [intl.formatMessage({ id: "highlights.keepSends" })] : []),
        ...(words
          ? [
              intl.formatMessage(
                { id: "highlights.keepWords" },
                { kind: video ? "video" : "photo" },
              ),
            ]
          : []),
        ...(mention ? [intl.formatMessage({ id: "highlights.keepMention" })] : []),
      ].join(" ")}
      {...(onAsk !== undefined && { onAsk })}
      onGo={async () => {
        const answer = await keep();
        if (answer.ok) {
          announcer.say("highlights.kept");
          setDone(true);
        }
        return answer;
      }}
    />
  );
}
