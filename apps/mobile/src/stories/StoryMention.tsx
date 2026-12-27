import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useEffectEvent, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { nameOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi, Outcome, PublicProfile } from "../session/controller";
import { AskedStep } from "./AskedStep";

/**
 * Whom the story on screen mentions: the name the account has now, as a link
 * to its page. A name that could not be read says nothing. The mentioned
 * person reads that it is them, and can take their name out.
 */
export function StoryMention({
  api,
  account,
  onAsk = () => {},
  onEnd,
  onRead,
}: {
  api: AccountApi;
  /** The mentioned account. */
  account: string;
  /** Hears that the person thinks about it, so that the story stays. */
  onAsk?: () => void;
  /** Takes the own name out, where that can be done. */
  onEnd?: () => Promise<Outcome<null>>;
  /** Hears whether the name could be read, unless it is the own one. */
  onRead?: (isRead: boolean) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const own = account === api.account;
  /** `none` for an account without a profile, `null` until the hub answered. */
  const [found, setFound] = useState<PublicProfile | "none" | null>(null);
  const say = useEffectEvent((isRead: boolean) => onRead?.(isRead));
  useEffect(() => {
    if (own) return;
    let shown = true;
    void api.readProfileOf(account).then((read) => {
      if (!shown) return;
      if (read.ok) setFound(read.value ?? "none");
      say(read.ok);
    });
    return () => {
      shown = false;
    };
  }, [api, account, own]);
  if (own) {
    return (
      <View style={{ gap: theme.space.sm }} testID="story-mention">
        <Text>{intl.formatMessage({ id: "stories.mention.own" })}</Text>
        {onEnd !== undefined && (
          <AskedStep
            label={intl.formatMessage({ id: "stories.mention.end" })}
            question={intl.formatMessage({ id: "stories.mention.endConfirm" })}
            onAsk={onAsk}
            onGo={onEnd}
          />
        )}
      </View>
    );
  }
  if (found === null) return null;
  const byline = found === "none" ? { kind: found } : { kind: "profile" as const, profile: found };
  const label = intl.formatMessage(
    { id: "stories.mention.of" },
    { name: isolate(nameOf(byline, intl)) },
  );
  return (
    <View style={{ flexDirection: "row" }} testID="story-mention">
      {found !== "none" ? (
        <PillButton {...linkTo(pageHref(found.handle, account))} label={label} />
      ) : (
        <Text>{label}</Text>
      )}
    </View>
  );
}
