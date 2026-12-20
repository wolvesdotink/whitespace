import type { SignedStory } from "@whitespace/crypto";
import { IconButton, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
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
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { type DeviceFlag, storyPublishedHere } from "./publishedHere";
import { StoryFrame } from "./StoryFrame";

/**
 * Where publishing stands. `kept` is the story signed for the text and
 * language on screen, held after a send that did not end in the hub's yes:
 * the hub may hold it, so "Try again" sends the same bytes, which name the
 * same story. A change of the text or the language drops it, and so does a
 * refusal after which the hub never publishes those bytes (`keepsStory`).
 */
type Sending =
  | { readonly kind: "open"; readonly problem: Problem | null; readonly kept: SignedStory | null }
  | { readonly kind: "sending" };

/**
 * Whether the signed story is kept for the next press. It is dropped only
 * after a refusal that holds for these bytes whatever the hub holds: its
 * text rules, a story signed too long ago or ahead of the hub's clock, a
 * deleted account, a device the hub no longer accepts. After anything
 * else it is kept, also after a refusal of the request alone, such as a
 * clock the hub refuses: an earlier try may have reached the hub, and
 * signing anew would then make a second story.
 */
function keepsStory(problem: Problem): boolean {
  switch (problem.kind) {
    case "story_text":
    case "story_stale":
    case "account_deleted":
    case "device_not_accepted":
      return false;
    default:
      return true;
  }
}

/**
 * Writes a text story and publishes it. The text lives here, in memory,
 * while the screen is open; leaving the screen or reloading the page drops
 * it. The preview is the frame the viewer shows, on the frame below the
 * panel, as the viewer shows it. Before the first story
 * this device publishes, the screen says above "Publish story" what expiry
 * cannot promise; afterwards one line says it short, with a way to read it
 * again. One press signs once and sends; while the hub's answer is out the
 * button says so and is off. After the hub took the story, the own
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
  const { announcer } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  useEffect(() => () => stop.abort(), [stop]);
  const [text, setText] = useState("");
  const [chosen, setChosen] = useState<string | null | undefined>(undefined);
  const [sending, setSending] = useState<Sending>({ kind: "open", problem: null, kept: null });
  // Read once: the sentences do not go away while the person reads them.
  const [before] = useState(() => published.get());
  const [reading, setReading] = useState(false);
  // A second press before the screen draws again finds this set.
  const running = useRef(false);
  const button = useRef<FocusTarget>(null);
  const failed = sending.kind === "open" && sending.problem !== null;
  useEffect(() => {
    if (failed) refocus(button.current);
  }, [failed]);

  const offered = useMemo(
    () => deviceLanguages(locales.map((locale) => locale.languageTag)),
    [locales],
  );
  // Until the person chooses, the story carries the device's first language.
  const language = chosen === undefined ? (offered[0] ?? null) : chosen;
  const room = roomOf(text);
  const kept = sending.kind === "open" ? sending.kept : null;
  const open = () => setSending({ kind: "open", problem: null, kept: null });

  const fail = (problem: Problem, keep: SignedStory | null) => {
    setSending({ kind: "open", problem, kept: keep });
    const { id, values } = messageOf(problem);
    announcer.say(id, values);
  };
  const publish = async () => {
    if (running.current || sending.kind !== "open") return;
    running.current = true;
    try {
      let story = sending.kept;
      if (story === null) {
        const signed = api.signStory(text, language);
        if (!signed.ok) return fail(signed.problem, null);
        story = signed.value;
      }
      setSending({ kind: "sending" });
      const answer = await api.publishStory(story, stop.signal);
      if (stop.signal.aborted) return;
      if (!answer.ok) return fail(answer.problem, keepsStory(answer.problem) ? story : null);
      published.set();
      announcer.say("storyWriter.published");
      router.replace(storiesHref(api.account));
    } finally {
      running.current = false;
    }
  };

  const problem = sending.kind === "open" ? sending.problem : null;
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
          <View style={{ flexDirection: "row" }}>
            <PillButton
              ref={button}
              variant="primary"
              label={intl.formatMessage({
                id:
                  sending.kind === "sending"
                    ? "storyWriter.publishing"
                    : kept !== null
                      ? "common.tryAgain"
                      : "storyWriter.publish",
              })}
              disabled={
                sending.kind === "sending" ||
                (kept === null && (room.kind === "empty" || room.kind === "over"))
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
          onChangeText={(next) => {
            setText(next);
            if (sending.kind === "open") open();
          }}
          multiline
          disabled={sending.kind === "sending"}
          {...(hint !== undefined && { hint })}
          {...(error !== undefined && { error })}
        />
        <LanguageChoice
          language={language}
          offered={offered}
          editable={sending.kind === "open"}
          why={intl.formatMessage({ id: "storyWriter.languageWhy" })}
          onChoose={(choice) => {
            setChosen(choice);
            open();
          }}
        />
      </Panel>
      <View style={{ height: PREVIEW_HEIGHT }}>
        <StoryFrame
          text={constructText(text)}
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
