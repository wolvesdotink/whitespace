import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Fold } from "../components/Choice";
import { type FocusTarget, refocus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { profileByHandle } from "../people/resolvePage";
import type { AccountApi, PublicProfile } from "../session/controller";
import { messageOf } from "../session/problems";
import type { Mentioned } from "../state/storyDraft";

/** The person of `profile` as somebody whom a story mentions. */
export const mentionOf = ({ account, display_name, handle }: PublicProfile): Mentioned => ({
  account,
  name: display_name.trim() || handle,
  handle,
});

/**
 * Whom a story mentions: a row that opens a field for a handle, and "Mention", which asks the
 * hub whose it is, or the name that stands and what takes it out again. A
 * handle in the field mentions nobody, so the screen that holds it as
 * `handle` publishes only once it is gone.
 */
export function MentionField({
  api,
  own,
  mention,
  handle,
  editable,
  onHandle,
  onMention,
}: {
  api: AccountApi;
  /** The account the story is by, which cannot mention itself. */
  own: string;
  mention: Mentioned | null;
  handle: string;
  editable: boolean;
  onHandle: (handle: string) => void;
  onMention: (mention: Mentioned | null) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [looking, setLooking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The field and the name take each other's place, and focus goes along.
  const took = (view: FocusTarget | null) => {
    if (view !== null) refocus(view);
  };
  const [moved, setMoved] = useState(false);
  const typed = useRef(handle);
  const type = (next: string) => {
    typed.current = next;
    setError(null);
    onHandle(next);
  };
  const look = async () => {
    if (looking || handle.trim() === "") return;
    setLooking(true);
    const found = await profileByHandle(api, handle, "organisation");
    setLooking(false);
    // An answer for a handle that no longer stands there names nobody.
    if (typed.current !== handle) return;
    if (!found.ok) {
      const { id, values } = messageOf(found.problem);
      setError(intl.formatMessage({ id }, values));
      return;
    }
    const chosen = mentionOf(found.value);
    if (chosen.account === own) {
      setError(intl.formatMessage({ id: "storyWriter.mention.own" }));
      return;
    }
    setMoved(true);
    type("");
    onMention(chosen);
  };
  if (mention !== null) {
    const { name } = mention;
    return (
      <View style={{ gap: theme.space.sm }} testID="story-mention">
        <Text>
          {intl.formatMessage(
            { id: "storyWriter.mention.chosen" },
            { name: isolate(name), handle: isolate(`@${mention.handle}`) },
          )}
        </Text>
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "storyWriter.mention.means" })}
        </Text>
        {editable && (
          <View style={{ flexDirection: "row" }}>
            <PillButton
              ref={moved ? took : null}
              label={intl.formatMessage({ id: "storyWriter.mention.remove" })}
              onPress={() => {
                setMoved(true);
                onMention(null);
              }}
            />
          </View>
        )}
      </View>
    );
  }
  const field = (
    <>
      <TextField
        testID="story-mention-handle"
        label={intl.formatMessage({ id: "storyWriter.mention.label" })}
        hint={intl.formatMessage({ id: "storyWriter.mention.hint" })}
        value={handle}
        onChangeText={type}
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        disabled={!editable}
        onSubmitEditing={() => void look()}
        {...(error !== null && { error })}
      />
      {handle.trim() !== "" && editable && (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            label={intl.formatMessage({ id: "storyWriter.mention.add" })}
            onPress={() => void look()}
          />
        </View>
      )}
    </>
  );
  return (
    <Fold
      icon="user"
      chosen={intl.formatMessage({ id: "storyWriter.mention.label" })}
      change={intl.formatMessage({ id: "storyWriter.mention.choose" })}
      editable={editable}
      buttonRef={moved ? took : undefined}
      open={() => field}
    />
  );
}
