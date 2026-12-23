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
import { type AccountNotice, DEVICES_PATH, noticeOf } from "./devices";

/** Section 6.5 of the identity protocol asks for a look once a day in an app that stays open. */
const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * Above every screen: who signed in to the account, until the person
 * dismisses it, and otherwise the offer of a push. It reads the devices and
 * checks the push when the app starts, when it comes to the front, once a
 * day and when the worker says so.
 */
export function AccountNotices({
  api,
  onShown,
}: {
  api: AccountApi;
  /** Hears whether one shows, which then keeps clear of the top edge for the screens below. */
  onShown: (shown: boolean) => void;
}) {
  const theme = useTheme();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const { devices, push } = storesFor(api);
  const { meta: all } = useSnapshot(devices);
  const { offered } = useSnapshot(push);
  const { title, body } = usePushWords();
  const storage = api.dismissedStorage();
  // Kept here too, for a storage that keeps nothing.
  const [here, setHere] = useState<readonly string[]>([]);
  const dismissed = [...here, ...(storage.read() ?? [])];
  const notice = noticeOf(all ?? [], dismissed);
  useEffect(() => {
    const look = () => void devices.refresh();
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
      front.remove();
      clearInterval(daily);
      stop();
    };
  }, [api, devices, push, router, title, body]);
  const shown = notice !== null || offered;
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
          {notice !== null ? (
            <SignInNotice notice={notice} dismiss={() => dismiss(notice.ids)} />
          ) : (
            <Panel testID="push-offer">
              <PushControl push={push} offer />
            </Panel>
          )}
        </View>
      </View>
    </SurfaceProvider>
  );
}

function SignInNotice({ notice, dismiss }: { notice: AccountNotice; dismiss: () => void }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  // The list itself says what the person can do.
  const elsewhere = usePathname() !== DEVICES_PATH;
  const values = { times: notice.ids.length, date: dateOf(notice.lastAt) };
  return (
    <Panel testID="account-notice">
      <Text role="alert">{intl.formatMessage({ id: "devices.someoneSignedIn" }, values)}</Text>
      {elsewhere && <Text>{intl.formatMessage({ id: "devices.limits" })}</Text>}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {elsewhere && (
          <PillButton
            label={intl.formatMessage({ id: "devices.title" })}
            {...linkTo(DEVICES_PATH)}
          />
        )}
        <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={dismiss} />
      </View>
    </Panel>
  );
}
