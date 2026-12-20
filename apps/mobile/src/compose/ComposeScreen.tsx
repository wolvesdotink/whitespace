import type { MessageId } from "@whitespace/i18n";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useFocusEffect, useRouter } from "expo-router";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { usePhotoMaxHeight } from "../page/PostImages";
import { PUBLISH_SHORT_SIDE } from "../photos/plan";
import type { AccountApi } from "../session/controller";
import { messageOf } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import {
  type Draft,
  givenUp,
  MAX_PHOTOS,
  type PendingKind,
  type PickRefusal,
} from "../state/draft";
import { PhotoDraft } from "./PhotoDraft";
import type { ComposeProblem } from "./refusals";
import { altRoomOf, deviceLanguages, languageName, roomOf } from "./rules";

const WAIT_REASONS: Record<Extract<Draft["publishing"], { kind: "waiting" }>["reason"], MessageId> =
  {
    network: "compose.wait.network",
    rate_limited: "compose.wait.rateLimited",
    unavailable: "compose.wait.unavailable",
    upload_running: "compose.wait.uploadRunning",
    unexpected: "compose.wait.unexpected",
    in_flight: "compose.wait.inFlight",
  };

function refusalText(intl: IntlShape, refused: PickRefusal): string {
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
    case "duplicate":
      return intl.formatMessage({ id: "compose.refused.duplicate" }, { name });
  }
}

/** Whether focus fell to the page, as when the focused control left the screen. */
function focusFell(): boolean {
  if (Platform.OS !== "web") return false;
  const active = document.activeElement;
  return active === null || active === document.body;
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

/**
 * The control of the action bar that takes focus when the control that
 * held it leaves the bar: the one that goes on from here. `null` while the
 * bar holds no enabled control.
 */
function barFocus(publishing: Draft["publishing"], pending: PendingKind): string | null {
  switch (publishing.kind) {
    case "open":
    case "published":
      return "bar:post";
    case "sending":
      return pending === "signed" ? null : "bar:stop";
    case "waiting":
      return "bar:try";
    case "kept":
      // A post given up offers only "Edit the post", which is then on.
      return givenUp(pending) ? "bar:edit" : "bar:send";
    case "checking":
      return null;
  }
}

/**
 * What the composer says of a post it holds while the hub may have it, or
 * while the app gives it up: only a post someone signed can be at the hub.
 */
function heldMessage(publishing: Draft["publishing"], pending: PendingKind): MessageId | null {
  if (publishing.kind !== "kept" && publishing.kind !== "checking") return null;
  const checking = publishing.kind === "checking";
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

/**
 * Writes a post of text, photos or both. The draft lives in the account's
 * `DraftStore`, so leaving the tab keeps it. Nothing leaves the device
 * before "Post": picked photos become copies here, and the copies wait.
 * The text and its language come first, then the photos. The post button
 * sits at the bottom, above the tab bar, with the sentence of what is
 * happening (progress, a pause, a kept post, a problem) right above it,
 * so both stay in view however many photos the post has. After the hub
 * took the post, the profile tab opens, where it is the newest post, if
 * the person is still here; if they went elsewhere meanwhile, they stay
 * there, and the app says that the post is published.
 */
export function ComposeScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const locales = useLocales();
  const maxHeight = usePhotoMaxHeight();
  const { draft } = storesFor(api);
  const state = useSnapshot(draft);
  const [choosing, setChoosing] = useState(false);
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
  // turns off: the README's table "The composer by keyboard" lists each
  // case. Controls are named "add", "language", "bar:<control>" for the
  // action bar, and "<photo key>:<control>", with "<photo key>:card" for a
  // photo's card.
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
  // On the web: whether the keyboard is in use in the action bar, and which
  // photo's card holds focus. Focus that falls to the page when its control
  // leaves fires no event, so these still say where it was. Keys and
  // pointers are heard in the capture phase, before a control can stop them.
  const barKeyboard = useRef(false);
  const focusedPhoto = useRef<string | null>(null);
  useEffect(() => {
    if (Platform.OS !== "web") return;
    const holders = (target: EventTarget | null) =>
      [...focusRefs.current]
        .filter(
          ([, holder]) => target instanceof Node && webElement(holder)?.contains(target) === true,
        )
        .map(([name]) => name);
    const inBar = (target: EventTarget | null) =>
      holders(target).some((name) => name.startsWith("bar:"));
    const onFocusIn = ({ target }: FocusEvent) => {
      const names = holders(target);
      const card = names.find((name) => name.endsWith(":card"));
      focusedPhoto.current = card === undefined ? null : card.slice(0, -":card".length);
      // Focus by Tab shows a ring; focus by a pointer does not.
      barKeyboard.current =
        names.some((name) => name.startsWith("bar:")) &&
        target instanceof Element &&
        keyboardFocus(target);
    };
    const onKeyDown = ({ target }: KeyboardEvent) => {
      if (inBar(target)) barKeyboard.current = true;
    };
    const onPointerDown = () => {
      barKeyboard.current = false;
    };
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("keydown", onKeyDown, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, []);
  // The photos of the last pick, in the order picked. Picks never overlap,
  // so the copies refused while a pick's copies are made are of this pick.
  const lastPick = useRef<readonly string[]>([]);

  // Closes the language choices and gives focus back to "Change language",
  // which opened them, as the frame choices do with "Frame". On the web,
  // Escape closes them too, with focus on "Change language" or a choice.
  const closeLanguages = useCallback(() => {
    setChoosing(false);
    setFocusNext("language");
  }, []);
  const languagesView = useRef<FocusTarget | null>(null);
  useEffect(() => {
    const block = webElement(languagesView.current);
    if (!choosing || block === null) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      closeLanguages();
    };
    block.addEventListener("keydown", onKey);
    return () => block.removeEventListener("keydown", onKey);
  }, [choosing, closeLanguages]);

  const offered = useMemo(
    () => deviceLanguages(locales.map((locale) => locale.languageTag)),
    [locales],
  );
  // Until the person chooses, the post carries the device's first language.
  const language = state.language === undefined ? (offered[0] ?? null) : state.language;
  const room = roomOf(state.text);
  const { publishing, photos } = state;
  const editable = publishing.kind === "open" || publishing.kind === "published";
  const making = photos.some((photo) => photo.copy.kind === "making");
  const altOver = photos.some((photo) => altRoomOf(photo.altText).kind === "over");
  const nothing = room.kind === "empty" && photos.length === 0;
  const withoutAlt = photos.filter((photo) => photo.altText.trim() === "").length;
  // Why Post is off, said beside it in words, so a disabled button does not
  // read as a broken one, to a screen reader or to anyone.
  const blocked: MessageId | null = nothing
    ? "compose.blocked.empty"
    : making
      ? "compose.blocked.making"
      : room.kind === "over" || altOver
        ? "compose.blocked.over"
        : null;

  // A refused photo leaves the screen. If focus was in its card, it goes on
  // to the next photo of the same pick still in the draft, or else to "Add
  // photos", which the refusal turns on again if the post was full.
  useEffect(() => {
    const gone = focusedPhoto.current;
    if (gone === null || !state.refused.some((refused) => refused.key === gone)) return;
    if (!focusFell()) return;
    focusedPhoto.current = null;
    const pick = lastPick.current;
    const next = pick
      .slice(pick.indexOf(gone) + 1)
      .find((key) => photos.some((photo) => photo.key === key));
    setFocusNext(next === undefined ? "add" : `${next}:alt`);
  }, [state.refused, photos]);

  // When a control of the action bar that had focus from the keyboard
  // leaves it, focus goes to the bar's control that goes on from here.
  // Focus the person moved elsewhere stays, and a press by mouse moves none.
  const barTarget = barFocus(publishing, state.pending);
  useEffect(() => {
    if (barTarget === null || !barKeyboard.current || !focusFell()) return;
    focus(focusRefs.current.get(barTarget) ?? null);
    barKeyboard.current = true;
  }, [barTarget]);

  const problem: ComposeProblem | null =
    publishing.kind === "open" || publishing.kind === "kept" ? publishing.problem : null;
  const textProblem = problem?.at === "text" ? problem.problem : null;
  const screenProblem = problem?.at === "screen" ? problem.problem : null;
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

  const languageLabel =
    language === null
      ? intl.formatMessage({ id: "compose.languageNone" })
      : languageName(language, intl.locale);

  const publish = async () => {
    const sent = await draft.publish(language);
    if (sent && here.current) router.navigate("/profile");
  };
  const tryNow = async () => {
    const sent = await draft.tryNow();
    if (sent && here.current) router.navigate("/profile");
  };
  const pick = async (kit: NonNullable<AccountApi["photos"]>) => {
    if (picking.current) return;
    picking.current = true;
    try {
      const picked = await kit.pick();
      const before = draft.getSnapshot().photos.length;
      const adding = draft.addPhotos(picked);
      lastPick.current = draft
        .getSnapshot()
        .photos.slice(before)
        .map((photo) => photo.key);
      const first = lastPick.current[0];
      if (first !== undefined && before + picked.length >= MAX_PHOTOS) {
        setFocusNext(`${first}:alt`);
      }
      await adding;
    } finally {
      picking.current = false;
    }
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
      label={intl.formatMessage({ id: "compose.edit" })}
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
        <PillButton
          ref={focusRef("bar:post")}
          variant="primary"
          label={intl.formatMessage({ id: "compose.post" })}
          disabled={blocked !== null}
          onPress={() => void publish()}
        />
      );
      break;
    case "sending":
      actions = (
        <>
          {!signed && stop}
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: "compose.posting" })}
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
            label={intl.formatMessage({ id: "compose.edit" })}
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

  const progress = publishing.kind === "sending" ? publishing.progress : null;
  const held = heldMessage(publishing, state.pending);
  const kit = api.photos;

  // What is happening now, said where the person looks when it matters:
  // right above the buttons that act on it, which stay in view.
  const status = (
    <>
      {publishing.kind === "published" && (
        <Text aria-live="polite">{intl.formatMessage({ id: "compose.published" })}</Text>
      )}
      {progress !== null && (
        // Not live: the store says once that the post is on its way, and
        // a line read at each upload would talk over the person.
        <Text testID="compose-progress" tone="muted">
          {progress.stage === "uploading"
            ? intl.formatMessage(
                { id: "compose.progress.uploading" },
                // The core reports how many the provider holds, before
                // and after each upload: the one on its way is the next.
                { place: Math.min(progress.held + 1, progress.total), photos: progress.total },
              )
            : intl.formatMessage({ id: "compose.progress.publishing" })}
        </Text>
      )}
      {publishing.kind === "waiting" && (
        <View testID="compose-waiting" style={{ gap: theme.space.xs }}>
          <Text>{intl.formatMessage({ id: WAIT_REASONS[publishing.reason] })}</Text>
          <Text tone="muted">
            {publishing.dueAt === null
              ? intl.formatMessage({ id: "compose.wait.stopped" })
              : intl.formatMessage(
                  { id: "compose.wait.at" },
                  { time: intl.formatTime(publishing.dueAt, { timeStyle: "short" }) },
                )}
          </Text>
        </View>
      )}
      {held !== null && <Notice text={intl.formatMessage({ id: held })} />}
      {screenProblem !== null && <ProblemNotice problem={screenProblem} />}
      {editable && blocked !== null && (
        <Text testID="compose-blocked" variant="caption" tone="muted">
          {intl.formatMessage({ id: blocked })}
        </Text>
      )}
    </>
  );

  return (
    <ActionScreen
      testID="compose"
      endSpace={tabBar}
      scroll={scroll}
      actions={
        <>
          {status}
          {actions}
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "compose.title" })}
        </Text>
        <TextField
          testID="compose-text"
          label={intl.formatMessage({ id: "compose.label" })}
          value={state.text}
          onChangeText={(text) => draft.setText(text)}
          multiline
          disabled={!editable}
          {...(hint !== undefined && { hint })}
          {...(fieldError !== undefined && { error: fieldError })}
        />
        <View ref={languagesView} style={{ gap: theme.space.sm }}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              flexWrap: "wrap",
              gap: theme.space.sm,
            }}
          >
            <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
              <Text tone="muted">
                {intl.formatMessage({ id: "compose.language" }, { language: languageLabel })}
              </Text>
            </View>
            {editable && (
              <PillButton
                ref={focusRef("language")}
                label={intl.formatMessage({ id: "compose.changeLanguage" })}
                expanded={choosing}
                onPress={() => setChoosing((open) => !open)}
              />
            )}
          </View>
          {choosing && editable && (
            <View
              testID="compose-languages"
              style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
            >
              {[...offered, null].map((choice) => (
                <PillButton
                  key={choice ?? "none"}
                  label={
                    choice === null
                      ? intl.formatMessage({ id: "compose.languageNone" })
                      : languageName(choice, intl.locale)
                  }
                  onPress={() => {
                    draft.setLanguage(choice);
                    closeLanguages();
                  }}
                />
              ))}
            </View>
          )}
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "compose.languageWhy" })}
          </Text>
        </View>
        {photos.map((photo, index) => {
          const photoProblem =
            problem !== null &&
            (problem.at === "alt" || problem.at === "photo") &&
            problem.photo === photo.key
              ? problem
              : null;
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
        {kit !== undefined && (
          <View style={{ gap: theme.space.sm }}>
            {editable && (
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  ref={focusRef("add")}
                  testID="compose-add-photos"
                  label={intl.formatMessage({
                    id: photos.length === 0 ? "compose.addPhotos" : "compose.addMorePhotos",
                  })}
                  disabled={photos.length >= MAX_PHOTOS}
                  onPress={() => void pick(kit)}
                />
              </View>
            )}
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "compose.photosPrivacy" }, { max: MAX_PHOTOS })}
            </Text>
            {withoutAlt > 0 && editable && (
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: "compose.altMissing" }, { photos: withoutAlt })}
              </Text>
            )}
          </View>
        )}
        {(state.refused.length > 0 || state.leftOut > 0) && (
          // One calm alert for the whole pick, at the size of the help text
          // around it, however many files it names. Each file's sentences
          // start a paragraph of their own, with an empty line between them.
          <Notice
            testID="compose-refused"
            size="caption"
            text={[
              ...state.refused.map((refused) => refusalText(intl, refused)),
              ...(state.leftOut > 0
                ? [
                    intl.formatMessage(
                      { id: "compose.leftOut" },
                      { photos: state.leftOut, max: MAX_PHOTOS },
                    ),
                  ]
                : []),
            ].join("\n\n")}
          />
        )}
      </Panel>
    </ActionScreen>
  );
}
