import { Panel, PillButton, SurfaceProvider, Text, useTheme } from "@whitespace/ui";
import { usePathname, useRouter } from "expo-router";
import { useEffect, useLayoutEffect, useState } from "react";
import { useIntl } from "react-intl";
import { AppState, ScrollView, useWindowDimensions, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { AddressNotice } from "../email/AddressNotice";
import { EMAIL_PATH } from "../email/email";
import { legalHref } from "../legal/routes";
import { VOICES_OFFERED } from "../members/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { changesSince, type KnownPasskey, knownOf, without } from "../passkeys/known";
import { namedOr, PASSKEYS_PATH, wantsId } from "../passkeys/passkeys";
import { useWish } from "../passkeys/wish";
import { PushControl, usePushTexts } from "../push/PushControl";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { KeptWords } from "../state/keptWords";
import { dateOf } from "../statements/sentences";
import { STOP_PATH } from "../stop/token";
import { type AccountNotice, DEVICES_PATH, noticesOf, someoneElse } from "./devices";
import { NoticePanel } from "./NoticePanel";
import { ReplacementOutcome } from "./ReplacementOutcome";
import { REPLACE_PATH, type ReplacementStore } from "./replacement";
import type { Stopped } from "./StoppedDevice";
import { TakeoverNotice } from "./TakeoverNotice";
import { takeoverId } from "./takeover";

/** Section 6.5 of the identity protocol asks for a look once a day in an app that stays open. */
const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * Above every screen: that somebody asked by mail to take over the account, for
 * as long as the hub says so, what happened to its keys, passkeys and email
 * address, until the person dismisses it, that the terms changed, until the
 * person dismisses that version, what the end of the app cut off, and otherwise
 * the offer of a push. It sends a waiting replacement of the words again, reads
 * the devices, the passkeys, the replacements and a way back by mail, fetches
 * what the device needs to post as an organisation, and checks the push, when
 * the app starts, when it comes to the front, once a day and when the worker
 * says so. `onStopped` hears whether the hub still takes this device's
 * requests.
 */
export function AccountNotices({
  api,
  only,
  onShown,
  onStopped,
}: {
  api: AccountApi;
  /**
   * `takeover`: the app still asks the person to keep the key to the account, so
   * everything waits but what would take the account away meanwhile.
   */
  only?: "takeover";
  /** Hears whether one shows, which then keeps clear of the top edge for the screens below. */
  onShown: (shown: boolean) => void;
  onStopped: (stopped: Stopped | null) => void;
}) {
  const theme = useTheme();
  const router = useRouter();
  const pathname = usePathname();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const {
    devices,
    passkeys,
    push,
    replacement,
    takeover: takeoverStore,
    address,
    kept,
    conversations,
    newNotifications,
  } = storesFor(api);
  const cutOff = useSnapshot(kept).length > 0;
  const { meta, first } = useSnapshot(devices);
  const { said, seen: replacements } = useSnapshot(replacement);
  const { offered } = useSnapshot(push);
  const texts = usePushTexts();
  const storage = api.dismissedStorage();
  // Kept here too, for a storage that keeps nothing.
  const [here, setHere] = useState<readonly string[]>([]);
  const dismissed = [...here, ...(storage.read() ?? [])];
  const all = meta?.devices;
  const terms = (meta?.changedTerms ?? []).filter((version) => !dismissed.includes(version));
  // What the person reads about their own replacement says it all.
  const untold = said === null ? replacements : null;
  const notices = noticesOf(all ?? [], untold, dismissed);
  const someone = replacements === null ? null : someoneElse(replacements);

  const { running, stopped: wasStopped } = useSnapshot(takeoverStore);
  const takeover = running !== null && !dismissed.includes(takeoverId(running)) ? running : null;
  // The list of devices says it too, also after "It was me".
  const tellsTakeover = (takeover !== null || wasStopped) && pathname !== DEVICES_PATH;

  // The page of the link in the mail stops one too, and knows nothing of this account.
  const isAtLink = pathname === STOP_PATH;
  useEffect(() => {
    if (!isAtLink) return;
    return () => {
      if (!isOver(replacement)) void takeoverStore.look();
    };
  }, [isAtLink, replacement, takeoverStore]);

  const own = all?.find((device) => device.own);
  const listed = useSnapshot(passkeys);
  const knownPasskeys = api.knownPasskeys();
  // Kept here too, for a storage that keeps nothing.
  const [knownHere, setKnownHere] = useState<readonly KnownPasskey[] | null>(null);
  const known = knownPasskeys.read() ?? knownHere;
  const isRead = listed.first.kind === "ready";
  const since = isRead ? changesSince(known, listed.items) : NOTHING;
  // The person chose what stays with a new key, so nothing about it is news.
  const chosen = said?.kind === "replaced";
  const tells = said === null && pathname !== PASSKEYS_PATH;
  // What this device asked for itself is told by a notice of its own.
  const wish = useWish(api, listed.items);
  const { listed: wished } = wish;
  const came = since.came.filter(({ id }) => id !== wished?.id);
  const news = tells ? { ...since, came } : NOTHING;
  const isOffered = tells && isRead && wish.isOffered && api.passkeys.offered;
  const isReady = tells && wished !== null && !wished.opened;
  const wanting = (tells ? (listed.meta?.requests ?? []) : []).filter(
    (one) => !one.own && !dismissed.includes(wantsId(one)),
  );
  const hasNews = hasChanged(news);
  const heard = useSnapshot(address);
  // The page of the address says what holds now.
  const addressNews = said === null && pathname !== EMAIL_PATH ? heard : null;
  const know = (now: readonly KnownPasskey[]) => {
    knownPasskeys.write(now);
    setKnownHere(now);
  };
  // What there is at the first look is no news.
  const learns = only === undefined && isRead && (known === null || (chosen && hasChanged(since)));
  // biome-ignore lint/correctness/useExhaustiveDependencies: once for each list, also if the storage keeps nothing.
  useEffect(() => {
    if (learns) know(knownOf(listed.items));
  }, [learns, listed.items]);
  const isDone = wished?.opened === true;
  // biome-ignore lint/correctness/useExhaustiveDependencies: once for each passkey.
  useEffect(() => {
    if (isDone) wish.settle(wished);
  }, [isDone]);
  const pausedUntil = own?.pausedUntil ?? null;
  const newUntil = own?.newUntil;
  const replaces = newUntil === null;
  // A look that failed says nothing, so it does not bring the app back.
  const [ended, setEnded] = useState(false);
  const refused = first.kind === "error" && first.problem.kind === "device_not_accepted";
  if (refused !== ended && (refused || first.kind === "ready")) setEnded(refused);
  const loading = first.kind === "loading";
  const replaced = replacements !== null && replacements.endedAt !== null;
  const recoveredAt = replacements?.recoveredAt ?? null;
  const reads = replacements?.endedByWayBack === true;
  useEffect(() => {
    // The directory's answer verified, so it needs no list of the devices.
    if (recoveredAt !== null) {
      kept.block(true);
      void conversations.block(true);
      onStopped({ kind: "recovered", at: recoveredAt, reads });
      return;
    }
    // What it was last holds until the next answer.
    if (loading) return;
    const blocked = ended || pausedUntil !== null;
    kept.block(blocked);
    void conversations.block(blocked);
    if (ended) onStopped({ kind: "ended", replaced });
    else onStopped(pausedUntil === null ? null : { kind: "paused", until: pausedUntil, replaces });
  }, [
    conversations,
    kept,
    onStopped,
    loading,
    pausedUntil,
    ended,
    replaced,
    recoveredAt,
    reads,
    replaces,
  ]);
  useEffect(() => () => onStopped(null), [onStopped]);

  useEffect(() => {
    const look = () => {
      // Whether the way back itself ended this device is all there is to learn then.
      if (replacement.getSnapshot().seen?.endedByWayBack !== true) void replacement.look();
      if (isOver(replacement)) return;
      void devices.refresh();
      void takeoverStore.look();
      if (only !== undefined) return;
      void passkeys.refresh();
      if (VOICES_OFFERED) void api.voice.receiveAll();
    };
    const check = () => {
      if (only === undefined && !isOver(replacement)) void push.check(texts);
    };
    look();
    check();
    const front = AppState.addEventListener("change", (state) => {
      if (state !== "active") return;
      look();
      // The person may come from the browser's settings.
      check();
    });
    const daily = setInterval(() => {
      look();
      check();
    }, DAY_MS);
    const stop = api.push.listen((message) => {
      if (message === "subscription_changed") return check();
      // A page that is open already reads nothing by itself. A sign-in that it
      // finds shows above the page the press leads to.
      look();
      if (isOver(replacement)) return;
      const anythingNew = async () => {
        await newNotifications.check();
        return newNotifications.getSnapshot();
      };
      void push.opens(texts, anythingNew).then((path) => router.navigate(path));
    });
    return () => {
      front.remove();
      clearInterval(daily);
      stop();
    };
  }, [
    api,
    only,
    devices,
    passkeys,
    newNotifications,
    push,
    replacement,
    takeoverStore,
    router,
    texts,
  ]);
  // The list of devices says the same, with the way to block one.
  const reminder =
    someone !== null &&
    dismissed.includes(someone) &&
    // Until the devices are read, nobody knows what this one can do about it.
    newUntil !== undefined &&
    pathname !== DEVICES_PATH;
  const isAboutOwn = isOffered || isReady;
  const stopped = ended || pausedUntil !== null || recoveredAt !== null;
  const hasOthers =
    only === undefined &&
    (said !== null ||
      notices.length > 0 ||
      hasNews ||
      addressNews !== null ||
      isAboutOwn ||
      wanting.length > 0 ||
      terms.length > 0 ||
      reminder ||
      cutOff ||
      offered);
  const shown = !stopped && pathname !== REPLACE_PATH && (tellsTakeover || hasOthers);
  // Before paint, or the screen below would jump.
  useLayoutEffect(() => {
    onShown(shown);
    return () => onShown(false);
  }, [shown, onShown]);
  if (!shown) return null;
  /** What the person knows of once they read one of the two sentences. */
  const told = (how: "came" | "went") =>
    how === "came" ? [...(known ?? []), ...news.came] : without(known ?? [], news.went);
  const dismiss = (ids: readonly string[]) => {
    const all = [...new Set([...dismissed, ...ids])];
    storage.write(all);
    setHere(all);
  };
  return (
    <SurfaceProvider surface="frame">
      <View
        style={{
          backgroundColor: theme.colors.frame,
          paddingTop: insets.top + theme.space.sm,
          paddingHorizontal: theme.layout.gutter,
        }}
      >
        <ScrollView
          // The screen below keeps some room, and a button that does not fit can be reached.
          style={{ flexGrow: 0, maxHeight: (height * 2) / 3 }}
          contentContainerStyle={{
            ...{ width: "100%", maxWidth: theme.layout.maxContentWidth, alignSelf: "center" },
          }}
        >
          {tellsTakeover && (
            <TakeoverNotice
              api={api}
              isMine={takeover && (() => dismiss([takeoverId(takeover)]))}
            />
          )}
          {hasOthers && (
            <>
              {said !== null && (
                <Panel testID="replacement-outcome">
                  <ReplacementOutcome
                    api={api}
                    said={said}
                    store={replacement}
                    start={() => router.navigate(REPLACE_PATH)}
                  />
                </Panel>
              )}
              {reminder && <Reminder newUntil={newUntil} />}
              {notices.map((notice) => (
                <Notice
                  key={notice.kind}
                  notice={notice}
                  dismiss={() => dismiss(notice.ids)}
                  wasSomeoneElse={() => {
                    // Which words they have is not read yet, so the notice stays.
                    if (someone !== null) dismiss([...notice.ids, someone]);
                    // It is one page, whether this device can make the new key already or not yet.
                    const without = notice.kind === "signed_in" ? notice.ids.join() : "";
                    router.navigate(
                      without === "" ? REPLACE_PATH : `${REPLACE_PATH}?without=${without}`,
                    );
                  }}
                />
              ))}
              {(["came", "went"] as const).map(
                (how) =>
                  news[how].length > 0 && (
                    <PasskeyNotice
                      key={how}
                      how={how}
                      passkeys={news[how]}
                      dismiss={() => know(told(how))}
                      wasSomeoneElse={() => {
                        // As above: without the reminder the notice stays.
                        if (someone !== null) {
                          know(told(how));
                          dismiss([someone]);
                        }
                        router.navigate(REPLACE_PATH);
                      }}
                    />
                  ),
              )}
              {addressNews !== null && (
                <AddressNotice
                  news={addressNews}
                  dismiss={address.dismiss}
                  wasSomeoneElse={() => {
                    // As above: without the reminder the notice stays.
                    if (someone !== null) {
                      address.dismiss();
                      dismiss([someone]);
                    }
                    router.navigate(REPLACE_PATH);
                  }}
                />
              )}
              {wanting.map((request) => (
                <WantsNotice
                  key={wantsId(request)}
                  signedInAt={request.signedInAt}
                  dismiss={() => dismiss([wantsId(request)])}
                />
              ))}
              {isAboutOwn && (
                <OwnPasskeyNotice
                  how={isReady ? "ready" : "offer"}
                  dismiss={isReady ? null : wish.end}
                />
              )}
              {terms.length > 0 && <TermsNotice dismiss={() => dismiss(terms)} />}
              <CutOffNotices kept={kept} />
              {said === null &&
                !tellsTakeover &&
                notices.length === 0 &&
                !hasNews &&
                addressNews === null &&
                !isAboutOwn &&
                wanting.length === 0 &&
                terms.length === 0 &&
                !reminder &&
                !cutOff && (
                  <Panel testID="push-offer">
                    <PushControl push={push} offer />
                  </Panel>
                )}
            </>
          )}
        </ScrollView>
      </View>
    </SurfaceProvider>
  );
}

const NOTHING: ReturnType<typeof changesSince> = { came: [], went: [] };

/** Whether somebody came back by mail since, so the hub takes nothing that this device signs. */
const isOver = (replacement: ReplacementStore) =>
  (replacement.getSnapshot().seen?.recoveredAt ?? null) !== null;

const hasChanged = ({ came, went }: ReturnType<typeof changesSince>) =>
  came.length + went.length > 0;

/**
 * Passkeys that came or went, and not by this device. Each opens the whole
 * account, so somebody else's is a reason for a new key.
 */
function PasskeyNotice({
  how,
  passkeys,
  dismiss,
  wasSomeoneElse,
}: {
  how: "came" | "went";
  passkeys: readonly KnownPasskey[];
  dismiss: () => void;
  wasSomeoneElse: () => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const none = intl.formatMessage({ id: "passkeys.noName" });
  const names = intl.formatList(passkeys.map(({ name }) => namedOr(name, none)));
  return (
    <NoticePanel
      sentence={intl.formatMessage({ id: `passkeys.${how}` }, { times: passkeys.length, names })}
    >
      <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={dismiss} />
      <PillButton label={intl.formatMessage({ id: "passkeys.title" })} {...linkTo(PASSKEYS_PATH)} />
      <PillButton
        label={intl.formatMessage({ id: "devices.someoneElse" })}
        onPress={wasSomeoneElse}
      />
    </NoticePanel>
  );
}

/** Another device wants a passkey of its own. The page of the passkeys asks. */
function WantsNotice({ signedInAt, dismiss }: { signedInAt: number; dismiss: () => void }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <NoticePanel
      sentence={intl.formatMessage({ id: "passkeys.wants" }, { date: dateOf(signedInAt) })}
    >
      <PillButton
        label={intl.formatMessage({ id: "passkeys.answer" })}
        {...linkTo(PASSKEYS_PATH)}
      />
      <PillButton label={intl.formatMessage({ id: "passkeys.later" })} onPress={dismiss} />
    </NoticePanel>
  );
}

/** For a device that another one let in: that it can have a passkey, or that the others agreed to it. */
function OwnPasskeyNotice({
  how,
  dismiss,
}: {
  how: "offer" | "ready";
  /** `null` where the page has the way to put it off. */
  dismiss: (() => void) | null;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <NoticePanel sentence={intl.formatMessage({ id: `passkeys.${how}Notice` })}>
      <PillButton
        label={intl.formatMessage({
          id: how === "offer" ? "passkey.save.press" : "passkeys.title",
        })}
        {...linkTo(PASSKEYS_PATH)}
      />
      {dismiss !== null && (
        <PillButton label={intl.formatMessage({ id: "passkeys.later" })} onPress={dismiss} />
      )}
    </NoticePanel>
  );
}

const SENTENCES = {
  signed_in: "devices.someoneSignedIn",
  blocked: "devices.someoneBlocked",
  replaced: "devices.wordsReplaced",
} as const;

function Notice({
  notice: { kind, ids, at },
  dismiss,
  wasSomeoneElse,
}: {
  notice: AccountNotice;
  dismiss: () => void;
  wasSomeoneElse: () => void;
}) {
  const intl = useIntl();
  const values = { times: ids.length, date: dateOf(at) };
  return (
    <NoticePanel
      sentence={intl.formatMessage({ id: SENTENCES[kind] }, values)}
      {...(kind === "replaced" && {
        help: intl.formatMessage({ id: "devices.wordsReplacedHelp" }),
      })}
    >
      <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={dismiss} />
      {kind !== "replaced" && (
        <PillButton
          label={intl.formatMessage({ id: "devices.someoneElse" })}
          onPress={wasSomeoneElse}
        />
      )}
    </NoticePanel>
  );
}

/** After a start: that a post or a story did not go out, or lost its files. */
function CutOffNotices({ kept }: { kept: KeptWords }) {
  const intl = useIntl();
  const theme = useTheme();
  const router = useRouter();
  return useSnapshot(kept).map(({ name, sent, photos, recording }) => (
    <Panel key={name} testID={`cut-off-${name}`}>
      {sent !== null && (
        <Text role="alert">{intl.formatMessage({ id: `cutOff.${name}.${sent}` })}</Text>
      )}
      {photos > 0 && <Text>{intl.formatMessage({ id: "cutOff.photos" })}</Text>}
      {recording && <Text>{intl.formatMessage({ id: "cutOff.recording" })}</Text>}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          label={intl.formatMessage({ id: "cutOff.open" })}
          onPress={() => {
            kept.dismiss(name);
            router.navigate(name === "post" ? "/create" : "/new-story");
          }}
        />
        <PillButton
          label={intl.formatMessage({ id: "devices.dismiss" })}
          onPress={() => kept.dismiss(name)}
        />
      </View>
    </Panel>
  ));
}

/** The terms differ from those the account accepted. It asks for no consent. */
function TermsNotice({ dismiss }: { dismiss: () => void }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  return (
    <Panel testID="terms-notice">
      <Text role="alert">{intl.formatMessage({ id: "legal.termsChanged" })}</Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          label={intl.formatMessage({ id: "legal.terms" })}
          {...linkTo(legalHref("terms"))}
        />
        <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={dismiss} />
      </View>
    </Panel>
  );
}

/** At each start, after "It was someone else", until the words are replaced. */
function Reminder({ newUntil }: { newUntil: number | null }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel testID="someone-else">
      <Text>
        {newUntil === null
          ? intl.formatMessage({ id: "devices.reminder" })
          : intl.formatMessage({ id: "devices.reminderNew" }, { date: dateOf(newUntil) })}
      </Text>
      <PillButton
        label={intl.formatMessage({ id: newUntil === null ? "replace.title" : "devices.title" })}
        {...linkTo(newUntil === null ? REPLACE_PATH : DEVICES_PATH)}
      />
    </Panel>
  );
}
