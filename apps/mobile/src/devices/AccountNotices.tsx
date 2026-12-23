import { Panel, PillButton, SurfaceProvider, Text, useTheme } from "@whitespace/ui";
import { usePathname, useRouter } from "expo-router";
import { useEffect, useLayoutEffect, useState } from "react";
import { useIntl } from "react-intl";
import { AppState, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useLinkTo } from "../navigation/useLinkTo";
import { PushControl, usePushWords } from "../push/PushControl";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import {
  type AccountNotice,
  DEVICES_PATH,
  noticesOf,
  type Replacements,
  someoneElse,
} from "./devices";
import type { Stopped } from "./StoppedDevice";

/** Section 6.5 of the identity protocol asks for a look once a day in an app that stays open. */
const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * Above every screen: what happened to the account's keys, until the person
 * dismisses it, and otherwise the offer of a push. It reads the devices and
 * the replacements of the words, and checks the push, when the app starts,
 * when it comes to the front, once a day and when the worker says so.
 * `onStopped` hears whether the hub still takes this device's requests.
 */
export function AccountNotices({
  api,
  onShown,
  onStopped,
}: {
  api: AccountApi;
  /** Hears whether one shows, which then keeps clear of the top edge for the screens below. */
  onShown: (shown: boolean) => void;
  onStopped: (stopped: Stopped | null) => void;
}) {
  const theme = useTheme();
  const router = useRouter();
  const pathname = usePathname();
  const insets = useSafeAreaInsets();
  const { devices, push } = storesFor(api);
  const { meta: all, first } = useSnapshot(devices);
  const [replacements, setReplacements] = useState<Replacements | null>(null);
  const { offered } = useSnapshot(push);
  const { title, body } = usePushWords();
  const storage = api.dismissedStorage();
  // Kept here too, for a storage that keeps nothing.
  const [here, setHere] = useState<readonly string[]>([]);
  const dismissed = [...here, ...(storage.read() ?? [])];
  const notices = noticesOf(all ?? [], replacements, dismissed);
  const someone = replacements === null ? null : someoneElse(replacements);

  const pausedUntil = all?.find(({ own }) => own)?.pausedUntil ?? null;
  // A look that failed says nothing, so it does not bring the app back.
  const [ended, setEnded] = useState(false);
  const refused = first.kind === "error" && first.problem.kind === "device_not_accepted";
  if (refused !== ended && (refused || first.kind === "ready")) setEnded(refused);
  const loading = first.kind === "loading";
  const replaced = replacements !== null && replacements.endedAt !== null;
  useEffect(() => {
    // What it was last holds until the next answer.
    if (loading) return;
    if (ended) onStopped({ kind: "ended", replaced });
    else onStopped(pausedUntil === null ? null : { kind: "paused", until: pausedUntil });
  }, [onStopped, loading, pausedUntil, ended, replaced]);
  useEffect(() => () => onStopped(null), [onStopped]);

  useEffect(() => {
    let live = true;
    const look = () => {
      void devices.refresh();
      // Without an answer the next look asks again.
      api.readReplacements().then(
        (read) => {
          if (live && read.ok) setReplacements(read.value);
        },
        () => {},
      );
    };
    const check = () => void push.check({ title, body });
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
      router.navigate(DEVICES_PATH);
      // A page that is open already reads nothing by itself.
      look();
    });
    return () => {
      live = false;
      front.remove();
      clearInterval(daily);
      stop();
    };
  }, [api, devices, push, router, title, body]);
  // The list of devices says the same, with the way to block one.
  const reminder = someone !== null && dismissed.includes(someone) && pathname !== DEVICES_PATH;
  const stopped = ended || pausedUntil !== null;
  const shown = !stopped && (notices.length > 0 || reminder || offered);
  // Before paint, or the screen below would jump.
  useLayoutEffect(() => {
    onShown(shown);
    return () => onShown(false);
  }, [shown, onShown]);
  if (!shown) return null;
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
        <View
          style={{ width: "100%", maxWidth: theme.layout.maxContentWidth, alignSelf: "center" }}
        >
          {reminder && <Reminder />}
          {notices.map((notice) => (
            <Notice
              key={notice.kind}
              notice={notice}
              dismiss={() => dismiss(notice.ids)}
              wasSomeoneElse={() => {
                // Which words they have is not read yet, so the notice stays.
                if (someone !== null) dismiss([...notice.ids, someone]);
                const [device] = notice.ids;
                const one = notice.kind === "signed_in" && notice.ids.length === 1;
                router.navigate(one ? `${DEVICES_PATH}?block=${device}` : DEVICES_PATH);
              }}
            />
          ))}
          {notices.length === 0 && !reminder && (
            <Panel testID="push-offer">
              <PushControl push={push} offer />
            </Panel>
          )}
        </View>
      </View>
    </SurfaceProvider>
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
  const theme = useTheme();
  const values = { times: ids.length, date: dateOf(at) };
  return (
    <Panel testID="account-notice">
      <Text role="alert">{intl.formatMessage({ id: SENTENCES[kind] }, values)}</Text>
      {kind === "replaced" && (
        <Text>{intl.formatMessage({ id: "devices.wordsReplacedHelp" })}</Text>
      )}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={dismiss} />
        {kind !== "replaced" && (
          <PillButton
            label={intl.formatMessage({ id: "devices.someoneElse" })}
            onPress={wasSomeoneElse}
          />
        )}
      </View>
    </Panel>
  );
}

/** At each start, after "It was someone else", until the words are replaced. */
function Reminder() {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel testID="someone-else">
      <Text>{intl.formatMessage({ id: "devices.reminder" })}</Text>
      <PillButton label={intl.formatMessage({ id: "devices.title" })} {...linkTo(DEVICES_PATH)} />
    </Panel>
  );
}
