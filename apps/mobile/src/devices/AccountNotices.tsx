import { Panel, PillButton, SurfaceProvider, Text, useTheme } from "@whitespace/ui";
import { usePathname } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { AppState, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { type AccountNotice, DEVICES_PATH, noticeOf } from "./devices";

/** Section 6.5 of the identity protocol asks for a look once a day in an app that stays open. */
const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * Above every screen: who signed in to the account, until the person
 * dismisses it. It reads the devices when the app starts, when it comes to
 * the front and once a day.
 */
export function AccountNotices({ api }: { api: AccountApi }) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const { devices } = storesFor(api);
  const { items } = useSnapshot(devices);
  const storage = api.dismissedStorage();
  // Kept here too, for a storage that keeps nothing.
  const [here, setHere] = useState<readonly string[]>([]);
  const dismissed = [...here, ...(storage.read() ?? [])];
  const notice = noticeOf(items, dismissed);
  useEffect(() => {
    const look = () => void devices.refresh();
    look();
    const front = AppState.addEventListener("change", (state) => {
      if (state === "active") look();
    });
    const daily = setInterval(look, DAY_MS);
    return () => {
      front.remove();
      clearInterval(daily);
    };
  }, [devices]);
  if (notice === null) return null;
  const dismiss = (ids: readonly string[]) => {
    storage.write([...dismissed, ...ids]);
    setHere([...dismissed, ...ids]);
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
          <SignInNotice notice={notice} dismiss={() => dismiss(notice.ids)} />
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
