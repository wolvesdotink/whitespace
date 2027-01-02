import type { MessageId } from "@whitespace/i18n";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useFocusEffect, useIsFocused, useRouter } from "expo-router";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { AreaChoice } from "../areas/AreaChoice";
import { PartnershipChoice } from "../collaborations/PartnershipChoice";
import { inWords } from "../collections/words";
import { commentChoices } from "../comments/AuthorControls";
import { ActionScreen } from "../components/ActionScreen";
import { Choice } from "../components/Choice";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { organisationPageHref } from "../organisations/routes";
import { usePhotoMaxHeight } from "../page/PostImages";
import { RuleLine } from "../page/RuleLine";
import { CameraStep } from "../photos/CameraStep";
import { PUBLISH_SHORT_SIDE } from "../photos/plan";
import type { PickedPhoto } from "../photos/prepare";
import { PageChoice } from "../places/PageChoice";
import { hidesElsewhere, PAGE_KINDS } from "../places/pages";
import { membersPostsHref } from "../projects/routes";
import { MAX_SECONDS, type PickedRecording, type RecordingUse } from "../recordings/prepare";
import type { AccountApi } from "../session/controller";
import { messageOf, postTextMessage } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import {
  type Draft,
  type DraftStore,
  givenUp,
  MAX_PHOTOS,
  type PendingKind,
  type PickRefusal,
  RECORDING,
} from "../state/draft";
import { isHere } from "../state/recording";
import { isCut } from "../state/uploadReport";
import { TopicChoice } from "../topics/TopicChoice";
import { TOPIC_NAMES } from "../topics/topics";
import { AdvertisingChoice } from "./AdvertisingChoice";
import { ComputerNotice } from "./ComputerNotice";
import { LanguageChoice } from "./LanguageChoice";
import { PhotoDraft } from "./PhotoDraft";
import { RecordingDraft, recordingRefusalText, wordsProblem } from "./RecordingDraft";
import type { ComposeProblem, PhotoFault } from "./refusals";
import { altRoomOf, deviceLanguages, roomOf } from "./rules";
import { useStanding } from "./standing";
import { UploadBar, UploadLine } from "./UploadBar";
import { VoiceChoice } from "./VoiceChoice";
import { languagesOf } from "./voices";

export const WAIT_REASONS: Record<
  Extract<Draft["publishing"], { kind: "waiting" }>["reason"],
  MessageId
> = {
  network: "compose.wait.network",
  rate_limited: "compose.wait.rateLimited",
  unavailable: "compose.wait.unavailable",
  node_off: "compose.wait.nodeOff",
  node_full: "compose.wait.nodeFull",
  node_slow: "compose.wait.nodeSlow",
  upload_running: "compose.wait.uploadRunning",
  unexpected: "compose.wait.unexpected",
  in_flight: "compose.wait.inFlight",
  scan_pending: "compose.wait.scan",
};

const FAULTS: Record<PhotoFault, MessageId> = {
  metadata: "compose.photo.fault.metadata",
  unreadable: "compose.photo.fault.unreadable",
  too_large: "compose.photo.fault.tooLarge",
  shape: "compose.photo.fault.shape",
};

/** Why a post or a story waits, and when the app tries again, if by itself. */
export function WaitingStatus({
  reason,
  dueAt,
  upload,
}: Omit<Extract<Draft["publishing"], { kind: "waiting" }>, "kind">) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View testID="compose-waiting" style={{ gap: theme.space.xs }}>
      {upload !== null && <UploadBar upload={upload} />}
      <Text>
        {intl.formatMessage({
          id: isCut(reason, upload) ? "compose.upload.gone" : WAIT_REASONS[reason],
        })}
      </Text>
      <Text tone="muted">
        {dueAt === null
          ? intl.formatMessage({ id: "compose.wait.stopped" })
          : intl.formatMessage(
              { id: "compose.wait.at" },
              { time: intl.formatTime(dueAt, { timeStyle: "short" }) },
            )}
      </Text>
    </View>
  );
}

/** Why the app did not take a picked file, and what to do instead. */
export function refusalText(
  intl: IntlShape,
  refused: Omit<PickRefusal, "key">,
  use: RecordingUse = "post",
): string {
  const { name, refusal } = refused;
  switch (refusal.kind) {
    case "not_image":
      return intl.formatMessage({ id: "compose.refused.notImage" }, { name });
    case "format":
      return intl.formatMessage({ id: "compose.refused.format" }, { name, format: refusal.format });
    case "too_large":
      return intl.formatMessage({ id: "compose.refused.tooLarge" }, { name });
    case "too_many_pixels":
      return intl.formatMessage({ id: "compose.refused.tooManyPixels" }, { name });
    case "too_small":
      return intl.formatMessage(
        { id: "compose.refused.tooSmall" },
        { name, side: PUBLISH_SHORT_SIDE },
      );
    case "undecodable":
      return intl.formatMessage({ id: "compose.refused.undecodable" }, { name });
    case "not_loaded":
      return intl.formatMessage({ id: "compose.refused.notLoaded" });
    case "duplicate":
      return intl.formatMessage({ id: "compose.refused.duplicate" }, { name });
    case "recording":
      return recordingRefusalText(intl, name, refusal.why, use, refusal.size);
  }
}

/**
 * Whether `element` has focus from the keyboard: the browser shows a focus
 * ring for it. A browser without `:focus-visible` counts as keyboard.
 */
function keyboardFocus(element: Element): boolean {
  try {
    return element.matches(":focus-visible");
  } catch {
    return true;
  }
}

/** Whether `element` is turned off, so it cannot hold focus. */
function turnedOff(element: Element): boolean {
  return element.matches(":disabled") || element.getAttribute("aria-disabled") === "true";
}

/**
 * What the composer says of a post it holds while the hub may have it, or
 * while the app gives it up: only a post someone signed can be at the hub.
 * Nobody publishes the draft of a part by that.
 */
function heldMessage(
  publishing: Draft["publishing"],
  pending: PendingKind,
  isPart: boolean,
): MessageId | null {
  if (publishing.kind !== "kept" && publishing.kind !== "checking") return null;
  const checking = publishing.kind === "checking";
  if (isPart && pending !== "none") {
    if (checking) return "collaborations.draft.withdrawing";
    return pending === "signed"
      ? "collaborations.draft.unknown"
      : "collaborations.draft.notWithdrawn";
  }
  switch (pending) {
    case "none":
      return null;
    case "signed":
      return checking ? "compose.withdrawing" : "compose.unknown";
    case "abandoning_signed":
      return checking ? "compose.withdrawing" : "compose.notWithdrawnSigned";
    case "unsigned":
    case "abandoning":
      return checking ? "compose.withdrawingUnsigned" : "compose.notWithdrawn";
  }
}

/** What the composer says of a post, and of a draft for a part of a collaboration. */
const WORDS = {
  post: {
    title: "compose.title",
    post: "compose.post",
    posting: "compose.posting",
    publishing: "compose.progress.publishing",
    published: "compose.published",
    edit: "compose.edit",
  },
  part: {
    title: "collaborations.draft.title",
    post: "collaborations.draft.submit",
    posting: "collaborations.draft.submitting",
    publishing: "collaborations.draft.submitting",
    published: "collaborations.draft.submitted",
    edit: "collaborations.draft.edit",
  },
  shared: {
    title: "sharedDrafts.write",
    post: "sharedDrafts.save",
    posting: "sharedDrafts.saving",
    publishing: "sharedDrafts.saving",
    published: "sharedDrafts.saved",
    edit: "compose.edit",
  },
} as const satisfies Record<string, Record<string, MessageId>>;

/** A draft for a part of a collaboration, which goes to the other side alone. */
export type PartToWrite = {
  readonly store: DraftStore;
  /** What the part shows, and what becomes of the draft. */
  readonly about: ReactNode;
  /** Whether it has a price. */
  readonly isPaid: boolean;
  /** Goes to the parts, also once the draft is submitted. */
  readonly leave: () => void;
};

/** A draft that the members of an organisation share. */
export type SharedToWrite = {
  readonly store: DraftStore;
  /** Who reads it, and what another member did with it meanwhile. */
  readonly about: ReactNode;
  /** Whether another member's version waits for an answer. Until then nothing is saved or posted. */
  readonly waits: boolean;
  /** Whether this device can sign a list of files for the organisation. Without that the text alone changes. */
  readonly signs: boolean;
  readonly leave: () => void;
  /** Goes on once the hub has the draft. */
  readonly saved: () => void;
};

/**
 * Writes a post of text, photos and a video or a sound. The draft lives in the account's
 * `DraftStore`, so leaving the tab keeps it. Nothing leaves the device
 * before "Post": picked files become copies here, and the copies wait.
 * The text and its language come first, then the video or the sound and the photos. The post button
 * sits at the bottom, above the tab bar, with the sentence of what is
 * happening (progress, a pause, a kept post, a problem) right above it,
 * so both stay in view however many photos the post has. After the hub
 * took the post, the profile tab opens, or the page of the organisation it
 * is by, where it is the newest post, if the person is still here; if they went elsewhere meanwhile, they stay
 * there, and the app says that the post is published.
 *
 * With `part` it writes a draft for that part. Who it is by is agreed, and
 * where it shows and who comments is decided once it is public.
 *
 * With `shared` it writes a draft of an organisation. The hub keeps its words,
 * files and label. What else a post has, the person chooses as they post it.
 */
export function ComposeScreen({
  api,
  part,
  shared,
}: {
  api: AccountApi;
  part?: PartToWrite;
  shared?: SharedToWrite;
}) {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const locales = useLocales();
  const maxHeight = usePhotoMaxHeight();
  const { draft: ownDraft, images } = storesFor(api);
  const own = part ?? shared;
  const draft = own?.store ?? ownDraft;
  const state = useSnapshot(draft);
  // A shared draft is saved, and posted from here once the hub has a version of it.
  const mayPost = state.voice !== null && draft.shared.version !== null;
  /** Whether the form asks where the post shows and who comments. */
  const chooses = part === undefined && (shared === undefined || mayPost);
  const kindOfForm = part !== undefined ? "part" : shared !== undefined ? "shared" : "post";
  // Once posted, the form has another draft, which has no version.
  const isPost =
    state.pending !== "none"
      ? !state.saves
      : state.publishing.kind === "published" && draft.shared.version === null;
  const say = WORDS[kindOfForm === "shared" && isPost ? "post" : kindOfForm];
  const standing = useStanding(
    api,
    useCallback(() => draft.afterRefusal("account_suspended"), [draft]),
  );
  // Whether a pick is open or its copies are being made. A press of "Add
  // photos" meanwhile does nothing: the button stays enabled, because a
  // disabled button loses focus on the web.
  const picking = useRef(false);
  // Whether this tab is the one on screen. A send can end after the person
  // left it, and then must not take them anywhere.
  const here = useRef(false);
  useFocusEffect(
    useCallback(() => {
      here.current = true;
      return () => {
        here.current = false;
      };
    }, []),
  );

  // Where focus goes when the control that holds it leaves the screen or
  // turns off: the README's section "The composer by keyboard". Controls
  // are named "text", "language", "languages" for the language block,
  // "topic", "area", "voice", "partnership", "advertising", "organisation", "project" and "comments" for the
  // blocks of those choices,
  // "add", "camera", "addRecording", "film", "recording:card" for the video or the sound,
  // "bar:<control>" for the action bar with "bar:status" for the
  // sentence above its buttons, and "<photo key>:<control>", with
  // "<photo key>:card" for a photo's card. Every control of the composer
  // that can hold focus is one of these or inside one.
  const focusRefs = useRef(new Map<string, FocusTarget>());
  const [focusNext, setFocusNext] = useState<string | null>(null);
  useEffect(() => {
    if (focusNext === null) return;
    setFocusNext(null);
    focus(focusRefs.current.get(focusNext) ?? null);
  }, [focusNext]);
  const focusRef = (name: string) => (view: FocusTarget | null) => {
    if (view === null) focusRefs.current.delete(name);
    else focusRefs.current.set(name, view);
  };
  // On the web: the names that hold the last focus in the composer, and
  // whether the keyboard put it there. Focus that falls to the page when
  // its control leaves fires no event, so these still say where it was.
  // Focus outside the composer, and a pointer press, clear `keyboard`. Keys
  // and pointers are heard in the capture phase, before a control can stop
  // them.
  const holding = useRef<readonly string[]>([]);
  const keyboard = useRef(false);
  // The control that held focus when the rule gave it to the status
  // sentence: the one place focus may go back to from there.
  const before = useRef<string | null>(null);
  // The names that contain `target`, innermost first: they nest, since
  // each contains it.
  const holders = useCallback((target: EventTarget | null) => {
    if (!(target instanceof Node)) return [];
    return [...focusRefs.current]
      .flatMap(([name, holder]) => {
        const element = webElement(holder);
        return element?.contains(target) === true ? [{ name, element }] : [];
      })
      .sort((a, b) => (a.element.contains(b.element) ? 1 : -1))
      .map(({ name }) => name);
  }, []);
  useEffect(() => {
    if (Platform.OS !== "web") return;
    const onFocusIn = ({ target }: FocusEvent) => {
      holding.current = holders(target);
      // Focus by Tab shows a ring; focus by a pointer does not.
      keyboard.current =
        holding.current.length > 0 && target instanceof Element && keyboardFocus(target);
    };
    const onKeyDown = ({ target }: KeyboardEvent) => {
      if (holders(target).length > 0) keyboard.current = true;
    };
    const onPointerDown = () => {
      keyboard.current = false;
    };
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("keydown", onKeyDown, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [holders]);
  // The photos of the last pick, in the order picked. A copy refused while
  // a pick's copies are made is of this pick; one refused after a new frame
  // may be of an earlier pick, and is then not in it.
  const lastPick = useRef<readonly string[]>([]);

  const offered = useMemo(
    () => deviceLanguages(locales.map((locale) => locale.languageTag)),
    [locales],
  );
  const { voice, unreadVoice } = state;
  const languages = languagesOf(voice, offered, shared !== undefined);
  const language = state.language === undefined ? languages.usual : state.language;
  const room = roomOf(state.text);
  const { publishing, photos, recording, pages, unread, unplaced } = state;
  // Which picks of a page are open.
  const [pickingPage, setPickingPage] = useState({ organisation: false, project: false });
  const hidden = hidesElsewhere(pages.project);
  // A post by an organisation can be in a project beside its page. While it
  // is not read who the post is by, nothing says whose projects to offer.
  const kinds =
    part !== undefined ||
    (shared !== undefined && !mayPost) ||
    state.partnership !== null ||
    unreadVoice !== null
      ? []
      : PAGE_KINDS.filter((kind) => voice === null || kind === "project");
  const editable = publishing.kind === "open" || publishing.kind === "published";
  const making = photos.some((photo) => photo.copy.kind === "making");
  const copying = recording?.copy.kind === "making";
  // Leaving the screen lets the phone sleep, and what runs goes on while it does not.
  const isAtWork =
    copying ||
    publishing.kind === "sending" ||
    (publishing.kind === "waiting" && publishing.reason === "scan_pending");
  const stayAwake =
    useIsFocused() && recording !== null && isAtWork ? api.recordings?.stayAwake : undefined;
  useEffect(() => stayAwake?.(), [stayAwake]);
  const drawing = recording?.copy.kind === "ready" && recording.copy.drawing;
  const words = recording === null ? null : wordsProblem(recording);
  // Who saves a draft with a file that somebody else added publishes nothing. Who posts it does.
  const savesAsItIs = shared !== undefined && recording !== null && !isHere(recording);
  const ticksToPost = savesAsItIs && !recording.rights;
  const maxPhotos = recording === null ? MAX_PHOTOS : MAX_PHOTOS - 1;
  const altOver =
    words === "over" || photos.some((photo) => altRoomOf(photo.altText).kind === "over");
  const nothing = room.kind === "empty" && photos.length === 0 && recording === null;
  const withoutAlt = photos.filter((photo) => photo.altText.trim() === "").length;
  // Why Post is off, said beside it in words, so a disabled button does not
  // read as a broken one, to a screen reader or to anyone.
  const blocked: MessageId | null =
    standing !== null
      ? "compose.blocked.account"
      : unplaced.some(({ problem }) => problem === null)
        ? "area.placing"
        : shared?.waits
          ? "sharedDrafts.blocked"
          : nothing
            ? shared !== undefined
              ? !shared.signs
                ? "sharedDrafts.emptyText"
                : api.recordings === undefined
                  ? "sharedDrafts.empty"
                  : "sharedDrafts.emptyAny"
              : api.recordings === undefined
                ? "compose.blocked.empty"
                : "compose.blocked.emptyAny"
            : making
              ? "compose.blocked.making"
              : copying
                ? "compose.blocked.recording"
                : drawing
                  ? "compose.blocked.picture"
                  : room.kind === "over" || altOver
                    ? "compose.blocked.over"
                    : words === "title"
                      ? "compose.blocked.title"
                      : recording?.rights === false && !savesAsItIs
                        ? "compose.blocked.rights"
                        : PAGE_KINDS.some((kind) => pickingPage[kind] || unread[kind] !== null)
                          ? "compose.blocked.pages"
                          : unreadVoice !== null
                            ? "compose.blocked.voice"
                            : null;

  // The rule of the README's "The composer by keyboard", the one place that
  // applies it, after every render: while the composer is on screen, the
  // page has focus and the keyboard put focus in the composer, focus never
  // falls to the page. When the control that holds it leaves or turns off,
  // focus goes, for a photo's card that left the draft, to the description
  // of the next photo of its pick still in the draft, else to "Add photos";
  // for the card of a video or a sound, to the button that adds one;
  // for everything else to the status sentence if it shows, else to the
  // text field. So a control of the action bar never hands focus to
  // another one, which a second Enter would press. Focus on the status
  // sentence stays there, unless the control that held focus before it is
  // there and on again. A move asked for by a press (`focusNext`) comes
  // first, and focus a pointer press put on a button is left alone.
  const cardPlace = (names: readonly string[]): string | null => {
    const card = names.find((name) => name.endsWith(":card"));
    if (card === undefined) return null;
    const gone = card.slice(0, -":card".length);
    if (gone === "recording") return recording === null ? "addRecording" : null;
    const kept = (key: string) => photos.some((photo) => photo.key === key);
    if (kept(gone)) return null;
    const pick = lastPick.current;
    const next = pick.includes(gone) ? pick.slice(pick.indexOf(gone) + 1).find(kept) : undefined;
    return next === undefined ? "add" : `${next}:alt`;
  };
  useEffect(() => {
    if (
      Platform.OS !== "web" ||
      !here.current ||
      !keyboard.current ||
      focusNext !== null ||
      !document.hasFocus()
    ) {
      return;
    }
    const element = (name: string) => webElement(focusRefs.current.get(name) ?? null);
    const active = document.activeElement;
    const status = element("bar:status");
    if (status !== null && active === status) {
      // A control that is off takes no focus, so this waits until it is on.
      if (before.current !== null) element(before.current)?.focus();
      return;
    }
    // Some browsers keep focus on a control that turns off; no focus event
    // came since it held focus in the composer, so `holding` still names it.
    const fell =
      active === null ||
      active === document.body ||
      (turnedOff(active) && holding.current.length > 0);
    if (!fell) return;
    const place = cardPlace(holding.current) ?? (status !== null ? "bar:status" : "text");
    if (place === "bar:status") before.current = holding.current[0] ?? null;
    element(place)?.focus();
    keyboard.current = true;
  });

  const problem: ComposeProblem | null =
    publishing.kind === "open" || publishing.kind === "kept" ? publishing.problem : null;
  const textProblem = problem?.at === "text" ? problem.problem : null;
  // The top of the form says already what `standing` says.
  const screenProblem =
    problem?.at === "screen" && problem.problem.kind !== standing?.kind ? problem.problem : null;
  // Said above "Post" and not at the photo, which can be out of sight there.
  const recordingRefusal =
    problem?.at === "recording"
      ? problem.refusal
      : problem?.at === "photo" && problem.photo === recording?.key
        ? problem.fault === "too_large"
          ? "too_large"
          : "damaged"
        : null;
  const fault =
    recordingRefusal !== null
      ? recordingRefusalText(intl, recording?.name ?? "", recordingRefusal)
      : problem?.at === "photo"
        ? intl.formatMessage(
            { id: "compose.photo.label" },
            {
              position: intl.formatMessage(
                { id: "compose.photo.position" },
                {
                  place: photos.findIndex((photo) => photo.key === problem.photo) + 1,
                  photos: photos.length,
                },
              ),
              alt: intl.formatMessage({ id: FAULTS[problem.fault] }),
            },
          )
        : null;
  const fieldError =
    textProblem !== null
      ? intl.formatMessage(messageOf(textProblem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "compose.over" }, { over: room.over })
        : undefined;
  const hint =
    room.kind === "left"
      ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
      : undefined;

  const shown =
    voice === null
      ? "/profile"
      : hidden && pages.project !== null
        ? membersPostsHref(pages.project.id, voice.id)
        : organisationPageHref(voice.id);
  const show = () => {
    if (part !== undefined) part.leave();
    // A post leaves the form with a draft that nobody has saved yet.
    else if (shared !== undefined && draft.shared.version !== null) shared.saved();
    else router.navigate(shown);
  };
  const send = async (sending: Promise<boolean>) => {
    const sent = await sending;
    // Whoever began the next post while the hub took the place stays with it.
    const isDone = draft.getSnapshot().publishing.kind === "published";
    if (sent && isDone && here.current) show();
  };
  const publish = () => send(draft.publish(language));
  const save = () => send(draft.save(language));
  const tryNow = () => send(draft.tryNow());
  const add = (picked: readonly PickedPhoto[]) => {
    const before = draft.getSnapshot().photos.length;
    const adding = draft.addPhotos(picked);
    lastPick.current = draft
      .getSnapshot()
      .photos.slice(before)
      .map((photo) => photo.key);
    const first = lastPick.current[0];
    if (first !== undefined && before + picked.length >= maxPhotos) {
      setFocusNext(`${first}:alt`);
    }
    return adding;
  };
  const pick = async (choose: () => Promise<readonly PickedPhoto[]>) => {
    if (picking.current) return;
    picking.current = true;
    try {
      await add(await choose());
    } finally {
      picking.current = false;
    }
  };

  const pickRecording = async (choose: () => Promise<PickedRecording | null>) => {
    if (picking.current) return;
    picking.current = true;
    const picked = await choose().finally(() => {
      picking.current = false;
    });
    if (picked !== null) addRecording(picked);
  };
  const addRecording = (picked: PickedRecording) => {
    void draft.addRecording(picked);
    setFocusNext("recording:card");
  };

  const pickCover = async (kit: NonNullable<AccountApi["photos"]>) => {
    if (picking.current) return;
    picking.current = true;
    const [picked] = await kit.pick(false).finally(() => {
      picking.current = false;
    });
    if (picked === undefined) return;
    void draft.addCover(picked);
    setFocusNext("recording:card");
  };

  // Stop is there while no signed post exists; once one may be at the hub,
  // only sending it again or giving it up ("Edit the post") goes on.
  const signed = state.pending === "signed";
  const stop = (
    <PillButton
      ref={focusRef("bar:stop")}
      label={intl.formatMessage({ id: "compose.stop" })}
      onPress={() => draft.stop()}
    />
  );
  const stopOrEdit = signed ? (
    <PillButton
      ref={focusRef("bar:edit")}
      label={intl.formatMessage({ id: say.edit })}
      onPress={() => void draft.edit()}
    />
  ) : (
    stop
  );

  let actions: ReactNode;
  switch (publishing.kind) {
    case "open":
    case "published":
      actions = (
        <>
          {shared !== undefined && (
            <PillButton
              ref={focusRef("bar:save")}
              variant={mayPost ? "soft" : "primary"}
              label={intl.formatMessage({ id: "sharedDrafts.save" })}
              disabled={blocked !== null}
              onPress={() => void save()}
            />
          )}
          {(shared === undefined || mayPost) && (
            <PillButton
              ref={focusRef("bar:post")}
              variant="primary"
              label={
                voice === null
                  ? intl.formatMessage({ id: say.post })
                  : intl.formatMessage({ id: "compose.postAs" }, { name: isolate(voice.name) })
              }
              disabled={blocked !== null || ticksToPost}
              onPress={() => void publish()}
            />
          )}
        </>
      );
      break;
    case "sending":
      actions = (
        <>
          {!signed && stop}
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: say.posting })}
            disabled
            onPress={() => {}}
          />
        </>
      );
      break;
    case "waiting":
      actions = (
        <>
          {stopOrEdit}
          <PillButton
            ref={focusRef("bar:try")}
            variant="primary"
            label={intl.formatMessage({
              id: publishing.dueAt === null ? "compose.tryAgain" : "compose.tryNow",
            })}
            onPress={() => void tryNow()}
          />
        </>
      );
      break;
    case "kept":
      actions = (
        <>
          <PillButton
            ref={focusRef("bar:edit")}
            label={intl.formatMessage({ id: say.edit })}
            disabled={state.pending === "none"}
            onPress={() => void draft.edit()}
          />
          {!givenUp(state.pending) && (
            <PillButton
              ref={focusRef("bar:send")}
              variant="primary"
              label={intl.formatMessage({ id: "compose.sendAgain" })}
              onPress={() => void publish()}
            />
          )}
        </>
      );
      break;
    case "checking":
      actions = (
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "compose.checking" })}
          disabled
          onPress={() => {}}
        />
      );
      break;
  }

  const { progress, upload } =
    publishing.kind === "sending" ? publishing : { progress: null, upload: null };
  const held = heldMessage(publishing, state.pending, part !== undefined);
  const kit = shared?.signs === false ? undefined : api.photos;
  // Of a draft that others read, what did not load is lost for them too.
  const missing =
    shared === undefined
      ? 0
      : state.refused.filter(({ refusal }) => refusal.kind === "not_loaded").length;
  const refusedPicks =
    missing === 0
      ? state.refused
      : state.refused.filter(({ refusal }) => refusal.kind !== "not_loaded");
  const isRecordingMissing = missing > 0 && state.refused.some(({ key }) => key === RECORDING);
  const recordingKit = shared?.signs === false ? undefined : api.recordings;
  const pickFile = recordingKit?.pickFile;

  // What is happening now, said where the person looks when it matters:
  // right above the buttons that act on it, which stay in view. It takes
  // focus, without being a Tab stop, when the control that held focus
  // leaves, so a screen reader reads what is happening.
  const statusShown =
    publishing.kind === "published" ||
    missing > 0 ||
    unplaced.some(({ problem }) => problem !== null) ||
    publishing.kind === "sending" ||
    publishing.kind === "waiting" ||
    held !== null ||
    screenProblem !== null ||
    fault !== null ||
    (editable && (blocked !== null || (mayPost && ticksToPost)));
  const status = statusShown && (
    <View
      ref={focusRef("bar:status")}
      testID="compose-status"
      tabIndex={-1}
      // The browser's focus ring, set off from the text it surrounds.
      style={{ gap: theme.space.sm, outlineOffset: theme.space.xs }}
    >
      {missing > 0 && (
        <Notice
          testID="draft-missing"
          text={intl.formatMessage(
            { id: isRecordingMissing ? "sharedDrafts.missingFiles" : "sharedDrafts.missing" },
            { photos: missing, files: missing },
          )}
        />
      )}
      {publishing.kind === "published" && missing === 0 && (
        // Not live: the announcements say it once, on every screen.
        <Text>{intl.formatMessage({ id: say.published })}</Text>
      )}
      {unplaced.map(({ post, area, problem, isUnsure }) => {
        const place = inWords(area.name, intl.locale);
        return (
          problem !== null && (
            <View key={post} testID="unplaced" style={{ gap: theme.space.sm }}>
              <Text>
                {intl.formatMessage({ id: "area.unplaced" }, { place, unsure: `${isUnsure}` })}
              </Text>
              <ProblemNotice problem={problem} />
              {(["placeAgain", "leaveUnplaced"] as const).map((act) => (
                <View key={act} style={{ alignItems: "flex-start" }}>
                  <PillButton
                    label={intl.formatMessage({ id: NAMED_LABELS[act].label })}
                    name={intl.formatMessage({ id: NAMED_LABELS[act].name }, { place })}
                    onPress={() => void draft[act](post)}
                  />
                </View>
              ))}
            </View>
          )
        );
      })}
      {upload !== null && <UploadLine report={upload} />}
      {publishing.kind === "sending" && (
        // Not live: the store says once that the post is on its way, and
        // a line read at each upload would talk over the person. Before
        // the first report, and for a post without photos, it publishes.
        <Text testID="compose-progress" tone="muted">
          {publishing.checking && progress?.stage !== "publishing"
            ? intl.formatMessage({ id: "compose.wait.scan" })
            : upload !== null
              ? intl.formatMessage({ id: "compose.progress.recording" })
              : progress?.stage === "uploading"
                ? intl.formatMessage(
                    { id: "compose.progress.uploading" },
                    // The core reports how many the provider holds, before
                    // and after each upload: the one on its way is the next.
                    { place: Math.min(progress.held + 1, progress.total), photos: progress.total },
                  )
                : intl.formatMessage({ id: say.publishing })}
        </Text>
      )}
      {publishing.kind === "waiting" && <WaitingStatus {...publishing} />}
      {held !== null && <Notice text={intl.formatMessage({ id: held })} />}
      {screenProblem !== null && <ProblemNotice problem={screenProblem} />}
      {fault !== null && <Notice text={fault} />}
      {editable && blocked !== null && (
        <Text testID="compose-blocked" variant="caption" tone="muted">
          {intl.formatMessage({ id: blocked })}
        </Text>
      )}
      {editable && blocked === null && mayPost && ticksToPost && (
        <Text testID="ticks-to-post" variant="caption" tone="muted">
          {intl.formatMessage({ id: "sharedDrafts.ticksToPost" })}
        </Text>
      )}
    </View>
  );

  const title = (
    <View style={{ minHeight: theme.touch.control, justifyContent: "center" }}>
      <Text variant={own === undefined ? "headline" : "title"} role="heading">
        {intl.formatMessage({ id: WORDS[kindOfForm].title })}
      </Text>
    </View>
  );
  const files = [
    ...(kit === undefined
      ? []
      : [intl.formatMessage({ id: "compose.photosPrivacy" }, { max: maxPhotos })]),
    ...(recordingKit === undefined || !editable || recording !== null
      ? []
      : [
          intl.formatMessage(
            { id: "compose.recording.privacy" },
            {
              minutes: MAX_SECONDS.post / 60,
              converts: recordingKit.converts ? "yes" : "no",
              // A browser makes a larger video smaller. The phones refuse it.
              limited: recordingKit.converts && Platform.OS === "web" ? "sound" : "both",
            },
          ),
        ]),
  ];

  return (
    <ActionScreen
      testID="compose"
      {...(own !== undefined && { back: own.leave, bar: title })}
      endSpace={tabBar}
      scroll={scroll}
      actions={
        <>
          {status}
          {actions}
        </>
      }
    >
      {own === undefined && title}
      {own?.about}
      <Panel gap="lg">
        {standing !== null && <ProblemNotice testID="compose-standing" problem={standing} />}
        <TextField
          ref={focusRef("text")}
          testID="compose-text"
          page
          label={intl.formatMessage({ id: "compose.label" })}
          value={state.text}
          onChangeText={(text) => draft.setText(text)}
          multiline
          disabled={!editable}
          {...(hint !== undefined && { hint })}
          {...(fieldError !== undefined && { error: fieldError })}
        />
        {(refusedPicks.length > 0 || state.leftOut > 0) && (
          // Above what the post holds, where a person looks after a pick,
          // however many photos there are. One calm alert for the whole pick,
          // at the size of help text, however many files it names. Each file's
          // sentences start a paragraph of their own, with an empty line
          // between them.
          <Notice
            testID="compose-refused"
            size="caption"
            text={[
              ...refusedPicks.map((refused) => refusalText(intl, refused)),
              ...(state.leftOut > 0
                ? [
                    intl.formatMessage(
                      { id: "compose.leftOut" },
                      { photos: state.leftOut, max: maxPhotos },
                    ),
                  ]
                : []),
            ].join("\n\n")}
          />
        )}
        {recording !== null && (
          <RecordingDraft
            key={recording.key}
            recording={recording}
            editable={editable}
            store={images}
            refused={
              problem?.at === "alt" && problem.photo === recording.key
                ? intl.formatMessage(postTextMessage(problem.code))
                : null
            }
            onWords={(words) => draft.setWords(words)}
            onRights={(rights) => draft.setRights(rights)}
            onMoment={(seconds) => void draft.choosePicture(seconds)}
            onRemove={() => {
              draft.removeRecording();
              setFocusNext("addRecording");
            }}
            {...(kit !== undefined && {
              cover: {
                onAdd: () => void pickCover(kit),
                onAlt: (text) => draft.setCoverAlt(text),
                onRemove: () => {
                  draft.removeCover();
                  setFocusNext("recording:card");
                },
              },
            })}
            cardRef={focusRef("recording:card")}
          />
        )}
        {recording !== null && <ComputerNotice api={api} organisation={draft.organisation} />}
        {photos.map((photo, index) => {
          const photoProblem =
            problem?.at === "alt" && problem.photo === photo.key ? problem : null;
          return (
            <PhotoDraft
              key={photo.key}
              photo={photo}
              place={index + 1}
              of={photos.length}
              editable={editable}
              maxHeight={maxHeight}
              problem={photoProblem}
              onAltText={(text) => draft.setAltText(photo.key, text)}
              onAspect={(aspect) => void draft.setAspect(photo.key, aspect)}
              onMove={(step) => {
                draft.movePhoto(photo.key, step);
                // At the start or the end the button that moved it is gone:
                // focus the other one, which the photo still has.
                const at = index + step;
                const towards = step === -1 ? "earlier" : "later";
                const edge = step === -1 ? at === 0 : at === photos.length - 1;
                const other = step === -1 ? "later" : "earlier";
                setFocusNext(`${photo.key}:${edge ? other : towards}`);
              }}
              onRemove={() => {
                draft.removePhoto(photo.key);
                setFocusNext("add");
              }}
              earlierRef={focusRef(`${photo.key}:earlier`)}
              laterRef={focusRef(`${photo.key}:later`)}
              altRef={focusRef(`${photo.key}:alt`)}
              cardRef={focusRef(`${photo.key}:card`)}
            />
          );
        })}
        {shared?.signs === false && (
          <Text testID="no-photos" variant="caption" tone="muted">
            {intl.formatMessage({ id: "sharedDrafts.noPhotos" })}
          </Text>
        )}
        {editable && (kit ?? recordingKit) !== undefined && (
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {kit !== undefined && (
              <PillButton
                ref={focusRef("add")}
                testID="compose-add-photos"
                icon="photo"
                label={intl.formatMessage({
                  id: photos.length === 0 ? "compose.addPhotos" : "compose.addMorePhotos",
                })}
                disabled={photos.length >= maxPhotos}
                onPress={() => void pick(() => kit.pick())}
              />
            )}
            {kit?.camera !== undefined && (
              <CameraStep
                camera={kit.camera}
                use={own === undefined ? "post" : null}
                disabled={photos.length >= maxPhotos}
                onTaken={(photo) => void add([photo])}
                buttonRef={focusRef("camera")}
              />
            )}
            {recordingKit !== undefined && recording === null && (
              <PillButton
                ref={focusRef("addRecording")}
                testID="compose-add-recording"
                icon="video"
                label={intl.formatMessage({
                  id: pickFile === undefined ? "compose.recording.add" : "storyWriter.addVideo",
                })}
                disabled={photos.length >= MAX_PHOTOS}
                onPress={() => void pickRecording(() => recordingKit.pick("post"))}
              />
            )}
            {pickFile !== undefined && recording === null && (
              <PillButton
                icon="folder"
                label={intl.formatMessage({ id: "compose.recording.addFile" })}
                disabled={photos.length >= MAX_PHOTOS}
                onPress={() => void pickRecording(() => pickFile("post"))}
              />
            )}
            {recordingKit?.film !== undefined && recording === null && (
              <CameraStep
                takes="video"
                camera={recordingKit.film}
                use={own === undefined ? "post" : null}
                disabled={photos.length >= MAX_PHOTOS}
                onTaken={addRecording}
                buttonRef={focusRef("film")}
              />
            )}
          </View>
        )}
        {withoutAlt > 0 && editable && (
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "compose.altMissing" }, { photos: withoutAlt })}
          </Text>
        )}
        {files.length > 0 && (
          <RuleLine label={intl.formatMessage({ id: "compose.files" })}>
            {files.map((sentence) => (
              <Text key={sentence} variant="caption" tone="muted">
                {sentence}
              </Text>
            ))}
          </RuleLine>
        )}
      </Panel>
      <Panel gap="lg">
        {own === undefined && (
          <VoiceChoice
            api={api}
            voice={voice}
            unread={unreadVoice}
            means={hidden ? "compose.voiceMeansMembers" : "compose.voiceMeans"}
            photos={photos}
            recording={recording}
            editable={editable}
            onPick={(id) => {
              draft.pickVoice(id);
              // The picks of a page leave with their blocks.
              setPickingPage({ organisation: false, project: false });
            }}
            onChoose={(chosen) => {
              draft.setVoice(chosen);
              setPickingPage({ organisation: false, project: false });
            }}
            blockRef={focusRef("voice")}
          />
        )}
        <LanguageChoice
          language={language}
          offered={languages.offered}
          editable={editable}
          why={intl.formatMessage({ id: "compose.languageWhy" })}
          onChoose={(choice) => draft.setLanguage(choice)}
          buttonRef={focusRef("language")}
          blockRef={focusRef("languages")}
        />
        {shared !== undefined && mayPost && (
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "sharedDrafts.onlyPost" })}
          </Text>
        )}
        {chooses && (
          <TopicChoice
            chosen={intl.formatMessage(
              { id: "topic.is" },
              {
                topic: intl.formatMessage({
                  id: state.topic === null ? "topic.none" : TOPIC_NAMES[state.topic],
                }),
              },
            )}
            editable={editable}
            onChoose={(topic) => draft.setTopic(topic)}
            blockRef={focusRef("topic")}
          />
        )}
        {chooses && (
          <AreaChoice
            api={api}
            chosen={intl.formatMessage(
              { id: "area.is" },
              {
                place:
                  state.area === null
                    ? intl.formatMessage({ id: "area.none" })
                    : inWords(state.area.name, intl.locale),
              },
            )}
            editable={editable}
            onChoose={(area) => draft.setArea(area)}
            blockRef={focusRef("area")}
          />
        )}
        {voice === null && unreadVoice === null && own === undefined && (
          <PartnershipChoice
            api={api}
            partnership={state.partnership}
            editable={editable}
            onChoose={(chosen) => {
              draft.setPartnership(chosen);
              if (chosen !== null) setPickingPage({ organisation: false, project: false });
            }}
            blockRef={focusRef("partnership")}
          />
        )}
        <AdvertisingChoice
          words="compose"
          checked={state.paidPartnership}
          paidFor={state.partnership !== null ? "partnership" : part?.isPaid ? "part" : null}
          editable={editable}
          onChange={(paid) => draft.setPaidPartnership(paid)}
          blockRef={focusRef("advertising")}
        />
        {kinds.map((kind) => (
          <PageChoice
            key={`${kind}-${voice?.id}`}
            api={api}
            kind={kind}
            voice={voice}
            page={pages[kind]}
            unread={unread[kind]}
            hidden={hidden && kind === "organisation"}
            editable={editable}
            onOpen={(on) => setPickingPage((now) => ({ ...now, [kind]: on }))}
            onChoose={(page) => draft.setPage(kind, page)}
            blockRef={focusRef(kind)}
          />
        ))}
        {!hidden && voice === null && (pages.organisation !== null || pages.project !== null) && (
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "compose.alsoProfile" })}
          </Text>
        )}
        {chooses && (
          <Choice
            icon="comments"
            testID="compose-comments"
            chosen={intl.formatMessage(
              { id: "compose.comments" },
              {
                from:
                  voice !== null && state.commentsFrom === "followers"
                    ? "voiceFollowers"
                    : state.commentsFrom,
              },
            )}
            change={intl.formatMessage({ id: "compose.changeComments" })}
            choices={commentChoices(voice !== null).map(({ from, label }) => ({
              key: from,
              label: intl.formatMessage({ id: label }),
            }))}
            editable={editable}
            onChoose={(from) => draft.setCommentsFrom(from)}
            blockRef={focusRef("comments")}
          />
        )}
      </Panel>
    </ActionScreen>
  );
}
