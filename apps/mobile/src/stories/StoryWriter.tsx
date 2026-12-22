import { IconButton, Notice, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useRouter } from "expo-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { LanguageChoice } from "../compose/LanguageChoice";
import { deviceLanguages, roomOf } from "../compose/rules";
import { storiesHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText } from "../session/controller";
import { messageOf } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { type DeviceFlag, storyPublishedHere } from "./publishedHere";
import { StoryFrame } from "./StoryFrame";

/**
 * Writes a text story and publishes it. The text, the language and the
 * signed story kept for "Try again" live in the account's story draft
 * (`storesFor(api).storyDraft`), so leaving the writer keeps them and
 * coming back shows them; a reload drops them. The preview is the frame
 * the viewer shows, on the frame below the panel, as the viewer shows it.
 * Before the first story this device publishes, the screen says above
 * "Publish story" what expiry cannot promise; afterwards one line says it
 * short, with a way to read it again. One press signs once and sends;
 * while the hub's answer is out the button says so and is off, also after
 * leaving and coming back. After a lost answer the screen says above "Try
 * again" that the story may already be published, and after a change of
 * the text or the language that the next press may make a second story.
 * After the hub took the story from a press on this screen, the own
 * stories open in the viewer, in place of this screen.
 */
export function StoryWriter({
  api,
  published = storyPublishedHere,
}: {
  api: AccountApi;
  published?: DeviceFlag;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const router = useRouter();
  const leave = useLeave();
  const locales = useLocales();
  const { storyDraft, images } = storesFor(api);
  const draft = useSnapshot(storyDraft);
  // A story the hub takes after the person left opens nothing.
  const shown = useRef(true);
  useEffect(
    () => () => {
      shown.current = false;
    },
    [],
  );
  // Read once: the sentences do not go away while the person reads them.
  const [before] = useState(() => published.get());
  const [reading, setReading] = useState(false);
  const button = useRef<FocusTarget>(null);
  const failed = draft.problem !== null;
  // Focus moves when a send fails on this screen, not when the writer
  // opens on a problem kept from before.
  const failedBefore = useRef(failed);
  useEffect(() => {
    if (failed && !failedBefore.current) refocus(button.current);
    failedBefore.current = failed;
  }, [failed]);

  const offered = useMemo(
    () => deviceLanguages(locales.map((locale) => locale.languageTag)),
    [locales],
  );
  // Until the person chooses, the story carries the device's first language.
  const language = draft.language === undefined ? (offered[0] ?? null) : draft.language;
  const text = draft.text;
  const room = roomOf(text);
  const kept = draft.kept;

  const publish = async () => {
    if (await storyDraft.publish(language, published)) {
      if (shown.current) router.replace(storiesHref(api.account));
    }
  };

  const problem = draft.problem;
  const textProblem = problem?.kind === "story_text" ? problem : null;
  const otherProblem = problem !== null && problem.kind !== "story_text" ? problem : null;
  const error =
    textProblem !== null
      ? intl.formatMessage(messageOf(textProblem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "storyWriter.over" }, { over: room.over })
        : undefined;
  const hint =
    room.kind === "left"
      ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
      : undefined;
  const expiry = (
    <View style={{ gap: theme.space.xs }} testID="story-expiry">
      {(["screenshot", "provider", "meaning"] as const).map((part) => (
        <Text key={part} variant="caption">
          {intl.formatMessage({ id: `storyWriter.expiry.${part}` })}
        </Text>
      ))}
    </View>
  );

  return (
    <ActionScreen
      testID="story-writer"
      actions={
        <View style={{ flexGrow: 1, gap: theme.space.sm }}>
          {before ? (
            <View style={{ gap: theme.space.sm }}>
              <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center" }}>
                <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 0 }}>
                  <Text variant="caption" tone="muted">
                    {intl.formatMessage({ id: "storyWriter.expiry.short" })}
                  </Text>
                </View>
                <PillButton
                  label={intl.formatMessage({ id: "storyWriter.expiry.read" })}
                  expanded={reading}
                  onPress={() => setReading((shown) => !shown)}
                />
              </View>
              {reading && expiry}
            </View>
          ) : (
            expiry
          )}
          {otherProblem !== null && <ProblemNotice problem={otherProblem} testID="story-problem" />}
          {draft.unanswered && (
            <Notice
              testID="story-unanswered"
              text={intl.formatMessage({
                id: kept !== null ? "storyWriter.mayBePublished" : "storyWriter.secondStory",
              })}
            />
          )}
          <View style={{ flexDirection: "row" }}>
            <PillButton
              ref={button}
              variant="primary"
              label={intl.formatMessage({
                id: draft.sending
                  ? "storyWriter.publishing"
                  : kept !== null
                    ? "common.tryAgain"
                    : "storyWriter.publish",
              })}
              disabled={
                draft.sending || (kept === null && (room.kind === "empty" || room.kind === "over"))
              }
              onPress={() => void publish()}
            />
          </View>
        </View>
      }
    >
      <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "storyWriter.title" })}
        </Text>
        <TextField
          testID="story-text"
          label={intl.formatMessage({ id: "storyWriter.label" })}
          value={text}
          onChangeText={(next) => storyDraft.setText(next)}
          multiline
          disabled={draft.sending}
          {...(hint !== undefined && { hint })}
          {...(error !== undefined && { error })}
        />
        <LanguageChoice
          language={language}
          offered={offered}
          editable={!draft.sending}
          why={intl.formatMessage({ id: "storyWriter.languageWhy" })}
          onChoose={(choice) => storyDraft.setLanguage(choice)}
        />
      </Panel>
      <View style={{ height: PREVIEW_HEIGHT }}>
        <StoryFrame
          store={images}
          content={{ kind: "text", text: constructText(text) }}
          caption={intl.formatMessage({ id: "storyWriter.previewCaption" })}
          label={intl.formatMessage({ id: "storyWriter.preview" })}
          testID="story-preview"
        />
      </View>
    </ActionScreen>
  );
}

/**
 * The preview's height. At 9:16 the frame is then 202 pt wide, narrower
 * than the column of a 360 pt screen, and a short text shows in display
 * type, as the screenshots of the browser suite show.
 */
const PREVIEW_HEIGHT = 360;
