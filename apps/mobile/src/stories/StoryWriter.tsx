import {
  Notice,
  Panel,
  PillButton,
  SurfaceProvider,
  Text,
  TextField,
  through,
  useTheme,
} from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useIsFocused, useRouter } from "expo-router";
import { type ComponentRef, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Pressable, StyleSheet, type TextInput, View } from "react-native";
import { PartnershipChoice } from "../collaborations/PartnershipChoice";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { AdvertisingChoice } from "../compose/AdvertisingChoice";
import { refusalText, WaitingStatus } from "../compose/ComposeScreen";
import { ComputerNotice } from "../compose/ComputerNotice";
import { LanguageChoice } from "../compose/LanguageChoice";
import { RecordingDraft } from "../compose/RecordingDraft";
import { altRoomOf, deviceLanguages, roomOf, wordsRoomOf } from "../compose/rules";
import { UploadLine } from "../compose/UploadBar";
import { VoiceChoice } from "../compose/VoiceChoice";
import { languagesOf, type Speaker } from "../compose/voices";
import { isolate } from "../i18n/isolate";
import { AdvertisingLabel } from "../page/AdvertisingLabel";
import { advertisingOf } from "../page/advertising";
import { RuleLine } from "../page/RuleLine";
import { projectStoriesHref, storiesHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { CameraStep } from "../photos/CameraStep";
import type { PreparedPhoto } from "../photos/prepare";
import { MAX_SECONDS } from "../recordings/prepare";
import { type AccountApi, constructText } from "../session/controller";
import { messageOf } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { ImageStore } from "../state/images";
import {
  holdsSigned,
  holdsStory,
  makingOf,
  type StoryDraftStore,
  type StoryProject,
  stoppable,
} from "../state/storyDraft";
import { localPicture } from "./localPicture";
import { MentionField } from "./MentionField";
import { PictureWords } from "./PictureWords";
import { type DeviceFlag, storyPublishedHere } from "./publishedHere";
import { PREVIEW_HEIGHT, StoryFrame } from "./StoryFrame";
import { WordsField } from "./WordsField";

/** The id of what says beside the button why the story is not published yet. */
const BLOCKED = "story-blocked";

/** The draft of a story for a part of a collaboration, which goes to the other side alone. */
type PartToTell = {
  readonly store: StoryDraftStore;
  /** What the part shows, and what becomes of the draft. */
  readonly about: ReactNode;
  /** Whether it has a price. */
  readonly isPaid: boolean;
  readonly leave: () => void;
  /** The organisation that delivers it, or `null` for the person. */
  readonly organisation: string | null;
};

/** A story that shows in a project, whose store says which and by whom. */
type InProject = { readonly store: StoryDraftStore; readonly leave: () => void };

/**
 * Writes a story, a text, a photo or a video, and publishes it. The story
 * and what "Try again" needs live in the account's story draft
 * (`storesFor(api).storyDraft`), so leaving the writer keeps them and
 * coming back shows them; a reload drops them. A text is written on the sheet
 * it will stand on, in the type it will have, so it needs no preview. A photo
 * shows in the frame the viewer shows, above its fields.
 * "Add a photo" shows where the platform can pick one: the photo then takes
 * the text's place, with a field for its description, until "Remove photo"
 * brings the text back. Under the description stands a field for words over the picture. "Add a video" does the same where the build offers
 * it, with the video's player and its picture as the composer has them, which
 * then are the preview.
 * Before the first story this device publishes, the screen says above the
 * field what expiry cannot promise; afterwards one line says it short, below it,
 * with a way to read it again. While a request is out the button
 * says so and is off, also after leaving and coming back, and "Stop" stands
 * beside it for a photo or a video until the hub may hold the story; while a photo
 * story waits for its next run, the screen says why and until when. After a
 * lost answer the screen says above "Try again" that the story may already
 * be published, and after a change of the story that the next press may
 * make a second one. After the hub took the story from a press on this
 * screen, the stories of its author open in the viewer, in place of this screen,
 * where those of an organisation can be deleted by whoever could publish them.
 * With `part` it writes a draft for that part and submits it. Who it is by is
 * agreed.
 * With `project` it writes a story for that project. Who it is by was chosen on
 * the way here, and who will see it stands above the field.
 */
export function StoryWriter({
  api,
  published = storyPublishedHere,
  part,
  project,
}: {
  api: AccountApi;
  published?: DeviceFlag;
  part?: PartToTell;
  project?: InProject;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const router = useRouter();
  const home = useLeave();
  const leave = (part ?? project)?.leave ?? home;
  const locales = useLocales();
  const { storyDraft: ownDraft, images } = storesFor(api);
  const storyDraft = (part ?? project)?.store ?? ownDraft;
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
  const button = useRef<FocusTarget>(null);
  const { status } = draft;
  const failed = status.kind === "waiting" || (status.kind === "open" && status.problem !== null);
  // Focus moves when a send fails or waits on this screen, not when the
  // writer opens on a problem kept from before.
  const failedBefore = useRef(failed);
  useEffect(() => {
    if (failed && !failedBefore.current) refocus(button.current);
    failedBefore.current = failed;
  }, [failed]);
  // "Stop" leaves the screen after a press on it, and once the hub may hold
  // the story. Focus stays in the bar and on none of its buttons: a second
  // Enter would publish the story.
  const bar = useRef<FocusTarget>(null);
  const canStop = stoppable(draft);
  const couldStop = useRef(canStop);
  useEffect(() => {
    if (!canStop && couldStop.current) refocus(bar.current);
    couldStop.current = canStop;
  }, [canStop]);
  // The photo or the video and what adds it take each other's place: focus
  // that was on the control that left goes on to the one that came.
  const add = useRef<FocusTarget>(null);
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const card = useRef<ComponentRef<typeof View>>(null);
  const addVideo = useRef<FocusTarget>(null);
  const kindBefore = useRef(draft.kind);
  useEffect(() => {
    if (draft.kind !== kindBefore.current) {
      const back = kindBefore.current === "video" ? addVideo : add;
      const came = { photo: field, video: card, text: back }[draft.kind];
      refocus(came.current);
    }
    kindBefore.current = draft.kind;
  }, [draft.kind]);

  const offered = useMemo(
    () => deviceLanguages(locales.map((locale) => locale.languageTag)),
    [locales],
  );
  const { voice, unreadVoice } = draft;
  const languages = languagesOf(voice, offered);
  const language = draft.language === undefined ? languages.usual : draft.language;
  const sending = status.kind === "sending";
  const [handle, setHandle] = useState("");
  const naming = handle.trim() !== "";
  const making = makingOf(draft);
  const blocked = naming
    ? "storyWriter.mention.open"
    : draft.kind === "video" && !making && !draft.recording.rights
      ? "compose.blocked.rights"
      : draft.kind === "text" && !holdsStory(draft) && !holdsSigned(draft)
        ? "storyWriter.empty"
        : null;
  const room =
    draft.kind === "text"
      ? roomOf(draft.text)
      : altRoomOf(draft.kind === "photo" ? draft.altText : draft.recording.words);
  // A description may stay empty; a text story may not.
  const fits =
    room.kind !== "over" &&
    (draft.kind === "text" ? room.kind !== "empty" : wordsRoomOf(draft.words.text).kind !== "over");
  const kept = holdsSigned(draft);
  const kit = api.photos;
  const videos = api.recordings?.stories === true ? api.recordings : undefined;

  const isAtWork =
    making || sending || (status.kind === "waiting" && status.reason === "scan_pending");
  const stayAwake =
    useIsFocused() && draft.kind === "video" && isAtWork ? api.recordings?.stayAwake : undefined;
  useEffect(() => stayAwake?.(), [stayAwake]);

  const publish = async () => {
    if (await storyDraft.publish(language, published)) {
      if (shown.current && part !== undefined) leave();
      else if (shown.current && draft.project !== null)
        router.replace(projectStoriesHref(draft.project.id, voice?.id));
      else if (shown.current)
        router.replace(voice ? storiesHref(voice.id, "editor") : storiesHref(api.account));
    }
  };

  const picking = useRef(false);
  const pick = async (choose: () => Promise<void>) => {
    // The button stays on while the picker is open or a copy is made: one
    // that turns off loses focus on the web.
    if (picking.current || making) return;
    picking.current = true;
    try {
      await choose();
    } finally {
      picking.current = false;
    }
  };
  const pickPhoto = async () => {
    const [file] = (await kit?.pick(false)) ?? [];
    if (file !== undefined) await storyDraft.addPhoto(file);
  };
  const pickVideo = async () => {
    const file = (await videos?.pick("story")) ?? null;
    if (file !== null) void storyDraft.addVideo(file);
  };

  const { progress, upload } =
    status.kind === "sending" ? status : { progress: null, upload: null };
  const problem = status.kind === "open" ? status.problem : null;
  const textProblem = problem?.kind === "story_text" ? problem : null;
  const wordsProblem = problem?.kind === "story_words" ? problem : null;
  const otherProblem = textProblem === null && wordsProblem === null ? problem : null;
  const error =
    textProblem !== null
      ? intl.formatMessage(messageOf(textProblem))
      : room.kind === "over"
        ? intl.formatMessage(
            { id: draft.kind === "text" ? "storyWriter.over" : "compose.alt.over" },
            { over: room.over },
          )
        : undefined;
  const hint =
    draft.kind === "photo"
      ? intl.formatMessage({ id: "compose.alt.hint" })
      : room.kind === "left"
        ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
        : undefined;
  const missing = draft.kind === "photo" && room.kind === "empty" ? "compose.altMissing" : null;
  const under = draft.kind === "text" && making ? "compose.photo.making" : missing;
  const position = intl.formatMessage({ id: "compose.photo.position" }, { place: 1, photos: 1 });
  const photo = draft.kind === "photo" ? draft.photo : null;
  // What the picture will carry, as the session constructs it.
  const laid =
    draft.kind === "text" ? null : { ...draft.words, text: constructText(draft.words.text) };
  const words = laid?.text ? laid : null;
  const preview = useMemo(() => (photo === null ? null : previewOf(photo)), [photo]);
  const expiry = (
    <View style={{ gap: theme.space.xs }} testID="story-expiry">
      {(["screenshot", "provider", "meaning"] as const).map((part) => (
        <Text key={part} variant="caption">
          {intl.formatMessage({ id: `storyWriter.expiry.${part}` })}
        </Text>
      ))}
    </View>
  );

  const marks = {
    cameBackAt: null,
    paidPartnership: draft.paidPartnership || part?.isPaid === true,
    ...(draft.partnership !== null && { paidBy: { name: draft.partnership.name } }),
  };
  const advertising = advertisingOf(marks, intl);
  const title = (
    <View style={{ minHeight: theme.touch.control, justifyContent: "center" }}>
      <Text variant="title" role="heading">
        {intl.formatMessage({
          id: part === undefined ? "storyWriter.title" : "collaborations.draft.title",
        })}
      </Text>
    </View>
  );
  const adds = draft.kind === "text" && (kit ?? videos) !== undefined && (
    <View style={{ gap: theme.space.sm }}>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {kit !== undefined && (
          <PillButton
            ref={add}
            icon="photo"
            label={intl.formatMessage({ id: "storyWriter.addPhoto" })}
            disabled={sending}
            onPress={() => void pick(pickPhoto)}
          />
        )}
        {kit?.camera !== undefined && (
          <CameraStep
            camera={kit.camera}
            use={part === undefined ? "story" : null}
            disabled={sending}
            onTaken={(shot) => void storyDraft.addPhoto(shot)}
            buttonRef={null}
          />
        )}
        {videos !== undefined && (
          <PillButton
            ref={addVideo}
            testID="story-add-video"
            icon="video"
            label={intl.formatMessage({ id: "storyWriter.addVideo" })}
            disabled={sending}
            onPress={() => void pick(pickVideo)}
          />
        )}
        {videos?.film !== undefined && (
          <CameraStep
            takes="video"
            camera={videos.film}
            use={part === undefined ? "story" : null}
            disabled={sending}
            onTaken={(film) => void storyDraft.addVideo(film)}
            buttonRef={null}
          />
        )}
      </View>
      {videos !== undefined && (
        <RuleLine label={intl.formatMessage({ id: "compose.files" })}>
          <Text variant="caption" tone="muted">
            {intl.formatMessage(
              { id: "storyWriter.video.hint" },
              { seconds: MAX_SECONDS.story, converts: videos.converts ? "yes" : "no" },
            )}
          </Text>
        </RuleLine>
      )}
      {under !== null && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: under }, { photos: 1 })}
        </Text>
      )}
      {draft.pick !== null && draft.pick !== "making" && (
        <Notice
          testID="story-refused"
          size="caption"
          text={refusalText(intl, draft.pick, "story")}
        />
      )}
    </View>
  );
  const textField = draft.kind !== "video" && (
    <TextField
      key={draft.kind}
      ref={field}
      testID={`story-${draft.kind}`}
      page={draft.kind === "text"}
      label={
        draft.kind === "text"
          ? intl.formatMessage({ id: "storyWriter.label" })
          : intl.formatMessage({ id: "compose.alt.label" }, { position })
      }
      value={draft.kind === "text" ? draft.text : draft.altText}
      onChangeText={(next) =>
        draft.kind === "text" ? storyDraft.setText(next) : storyDraft.setAltText(next)
      }
      multiline
      disabled={sending}
      {...(hint !== undefined && { hint })}
      {...(error !== undefined && { error })}
    />
  );

  return (
    <ActionScreen
      testID="story-writer"
      back={leave}
      bar={title}
      actions={
        <View
          ref={bar}
          testID="story-actions"
          role="group"
          aria-label={intl.formatMessage({ id: "storyWriter.title" })}
          tabIndex={-1}
          style={{ flexGrow: 1, gap: theme.space.sm, outlineOffset: theme.space.xs }}
        >
          {status.kind === "waiting" && <WaitingStatus {...status} />}
          {upload !== null && (
            // Not live, as in the composer.
            <View testID="story-progress" style={{ gap: theme.space.sm }}>
              <UploadLine report={upload} />
              <Text tone="muted">{intl.formatMessage({ id: "compose.progress.recording" })}</Text>
            </View>
          )}
          {status.kind === "sending" &&
            status.checking &&
            (progress?.stage ?? "registering") === "registering" && (
              // Not live: the store says it once.
              <Text testID="story-checking" tone="muted">
                {intl.formatMessage({ id: "compose.wait.scan" })}
              </Text>
            )}
          {otherProblem !== null && <ProblemNotice problem={otherProblem} testID="story-problem" />}
          {/* The hub keeps one draft of a part at a time, so a second one harms nobody. */}
          {draft.unanswered && part === undefined && (
            <Notice
              testID="story-unanswered"
              text={intl.formatMessage({
                id: !kept
                  ? "storyWriter.secondStory"
                  : project === undefined
                    ? "storyWriter.mayBePublished"
                    : "storyWriter.project.mayBePublished",
              })}
            />
          )}
          {blocked !== null && (
            <Text nativeID={BLOCKED} testID={BLOCKED} variant="caption" tone="muted">
              {intl.formatMessage(
                { id: blocked },
                { adds: kit === undefined ? "none" : videos === undefined ? "photo" : "any" },
              )}
            </Text>
          )}
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {canStop && (
              <PillButton
                label={intl.formatMessage({ id: "compose.stop" })}
                onPress={() => storyDraft.stop()}
              />
            )}
            <View style={{ flexGrow: 1, flexShrink: 1 }}>
              <PillButton
                ref={button}
                variant="primary"
                label={intl.formatMessage(
                  {
                    id: sending
                      ? part === undefined
                        ? "storyWriter.publishing"
                        : "collaborations.draft.submitting"
                      : status.kind === "waiting" && status.dueAt !== null
                        ? "compose.tryNow"
                        : kept || status.kind === "waiting"
                          ? "common.tryAgain"
                          : part !== undefined
                            ? "collaborations.draft.submit"
                            : voice === null
                              ? "storyWriter.publish"
                              : "storyWriter.publishAs",
                  },
                  voice === null ? undefined : { name: isolate(voice.name) },
                )}
                disabled={
                  sending || making || blocked !== null || unreadVoice !== null || (!kept && !fits)
                }
                {...(blocked !== null && { describedBy: BLOCKED })}
                onPress={() => void publish()}
              />
            </View>
          </View>
        </View>
      }
    >
      {part?.about}
      {part === undefined && draft.project !== null && (
        <WhoWillSee project={draft.project} voice={voice} />
      )}
      {part === undefined && !before && expiry}
      {draft.kind === "text" && (
        <View style={{ gap: theme.space.sm }}>
          {advertising !== null && (
            <AdvertisingLabel
              text={advertising}
              payer={undefined}
              testID="story-preview-advertising"
            />
          )}
          <View
            style={{
              minHeight: PREVIEW_HEIGHT,
              padding: theme.space.xl,
              borderRadius: theme.radius.panel,
              backgroundColor: theme.colors.panel,
            }}
          >
            {/* A press beside the words writes too, as on a sheet of paper. */}
            <Pressable
              accessible={false}
              focusable={false}
              tabIndex={-1}
              onPress={() => field.current?.focus()}
              style={StyleSheet.absoluteFill}
            />
            <SurfaceProvider surface="panel">
              <View style={[{ flexGrow: 1, gap: theme.space.lg }, through]}>
                <View style={[{ flexGrow: 1, justifyContent: "center" }, through]}>
                  {textField}
                </View>
                {adds}
              </View>
            </SurfaceProvider>
          </View>
        </View>
      )}
      {draft.kind === "photo" && preview !== null && (
        // A picked photo shows at once.
        <View style={{ height: PREVIEW_HEIGHT }}>
          <StoryFrame
            store={preview.store}
            content={{
              kind: "image",
              words,
              image: { ...preview.image, altText: constructText(draft.altText) },
            }}
            marks={marks}
            label={intl.formatMessage({ id: "storyWriter.preview" })}
            testID="story-preview"
          />
        </View>
      )}
      {draft.kind !== "text" && (
        <Panel gap="lg">
          {draft.kind === "video" ? (
            <>
              <RecordingDraft
                recording={draft.recording}
                editable={!sending}
                store={images}
                refused={textProblem && intl.formatMessage(messageOf(textProblem))}
                {...(words !== null && {
                  over: <PictureWords words={words} testID="story-preview-words" />,
                })}
                onWords={(words) => storyDraft.setAltText(words)}
                onRights={(rights) => storyDraft.setRights(rights)}
                onMoment={(seconds) => void storyDraft.choosePicture(seconds)}
                onRemove={() => storyDraft.removeMedia()}
                cardRef={card}
              />
              <ComputerNotice api={api} organisation={draft.voice?.id ?? null} />
            </>
          ) : (
            textField
          )}
          <WordsField
            words={draft.words}
            editable={!sending}
            refused={wordsProblem && intl.formatMessage(messageOf(wordsProblem))}
            onText={(text) => storyDraft.setWords({ text })}
            onPlace={(place) => storyDraft.setWords({ place })}
          />
          {draft.kind === "photo" && (
            <View style={{ gap: theme.space.sm }}>
              {under !== null && (
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({ id: under }, { photos: 1 })}
                </Text>
              )}
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  icon="trash"
                  label={intl.formatMessage({ id: "storyWriter.removePhoto" })}
                  disabled={sending}
                  onPress={() => storyDraft.removeMedia()}
                />
              </View>
            </View>
          )}
        </Panel>
      )}
      <Panel gap="lg">
        {part === undefined && draft.project === null && (
          <VoiceChoice
            api={api}
            voice={voice}
            unread={unreadVoice}
            means="storyWriter.voiceMeans"
            editable={!sending}
            onPick={(id) => storyDraft.pickVoice(id)}
            onChoose={(chosen) => storyDraft.setVoice(chosen)}
          />
        )}
        <MentionField
          api={api}
          own={part?.organisation ?? voice?.id ?? api.account}
          mention={draft.mention}
          handle={handle}
          editable={!sending}
          onHandle={setHandle}
          onMention={(mention) => storyDraft.setMention(mention)}
        />
        <LanguageChoice
          language={language}
          offered={languages.offered}
          editable={!sending}
          why={intl.formatMessage({ id: "storyWriter.languageWhy" })}
          onChoose={(choice) => storyDraft.setLanguage(choice)}
        />
        {voice === null && unreadVoice === null && (part ?? project) === undefined && (
          <PartnershipChoice
            api={api}
            partnership={draft.partnership}
            editable={!sending}
            onChoose={(chosen) => storyDraft.setPartnership(chosen)}
          />
        )}
        <AdvertisingChoice
          words="storyWriter"
          checked={draft.paidPartnership}
          paidFor={draft.partnership !== null ? "partnership" : part?.isPaid ? "part" : null}
          editable={!sending}
          onChange={(paid) => storyDraft.setPaidPartnership(paid)}
        />
      </Panel>
      {part === undefined && before && (
        <View>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "storyWriter.expiry.short" })}
          </Text>
          <RuleLine label={intl.formatMessage({ id: "storyWriter.expiry.read" })}>
            {expiry}
          </RuleLine>
        </View>
      )}
    </ActionScreen>
  );
}

/** Who will see a story in `project`, by `voice` or by the person, and who can take it off. */
function WhoWillSee({ project, voice }: { project: StoryProject; voice: Speaker | null }) {
  const intl = useIntl();
  const theme = useTheme();
  const values = {
    project: isolate(project.name),
    voice: voice === null ? "none" : "organisation",
    name: isolate(voice?.name ?? ""),
  };
  return (
    <View testID="story-readers" aria-live="polite" style={{ gap: theme.space.xs }}>
      <Text>{intl.formatMessage({ id: `storyWriter.project.${project.readers}` }, values)}</Text>
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "storyWriter.project.off" }, values)}
      </Text>
    </View>
  );
}

/**
 * What `StoryFrame` needs to draw a photo of the draft: an image store of
 * its own that answers with the copy on this device. The story draft owns
 * the copy's address and frees it.
 */
function previewOf(photo: PreparedPhoto) {
  const { contentId, size, uri, width, height } = photo;
  const drawn = { uri, width, height, bytes: size, release: () => undefined };
  return {
    store: new ImageStore(async () => ({ kind: "shown", image: drawn, hintsFit: false })),
    image: localPicture(contentId, { ...photo, altText: "" }, photo.aspect),
  };
}
