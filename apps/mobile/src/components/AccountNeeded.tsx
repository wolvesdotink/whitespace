import { type IconName, PillButton } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { Unavailable } from "../session/environment-types";
import { useSession } from "../session/SessionProvider";
import { BottomBar } from "./BottomBar";
import { NotBuiltScreen } from "./NotBuiltScreen";

const UNAVAILABLE = {
  native_binding: { titleId: "unavailable.nativeTitle", bodyId: "unavailable.nativeBody" },
  no_webassembly: { titleId: "unavailable.wasmTitle", bodyId: "unavailable.wasmBody" },
  core_failed: { titleId: "unavailable.coreTitle", bodyId: "unavailable.coreBody" },
  core_slow: { titleId: "unavailable.coreSlowTitle", bodyId: "unavailable.coreSlowBody" },
  no_storage: { titleId: "unavailable.storageTitle", bodyId: "unavailable.storageBody" },
  no_hub: { titleId: "unavailable.hubTitle", bodyId: "unavailable.hubBody" },
} as const satisfies Record<Unavailable, unknown>;

/**
 * What a screen that needs a signed-in account shows without one: where
 * this build cannot hold an account, that and why, with "Try again" where
 * it can help; while the session reads this device, that it is getting
 * ready. The tabs and pages show only once onboarding is through, so a
 * signed-out device never sees this. A page outside the tabs passes
 * `leave`, which "Back" calls.
 */
export function AccountNeeded({
  icon,
  testID,
  leave,
}: {
  icon: IconName;
  testID?: string;
  leave?: () => void;
}) {
  const intl = useIntl();
  const screen = <Explanation icon={icon} {...(testID !== undefined && { testID })} />;
  if (leave === undefined) return screen;
  return (
    <View style={{ flex: 1 }}>
      {screen}
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}

function Explanation({ icon, testID }: { icon: IconName; testID?: string }) {
  const { state, actions } = useSession();
  if (state.status === "unavailable") {
    return (
      <NotBuiltScreen
        icon={icon}
        {...(testID !== undefined && { testID })}
        {...UNAVAILABLE[state.reason]}
        {...((state.reason === "core_failed" || state.reason === "core_slow") && {
          action: { labelId: "common.tryAgain", onPress: () => void actions.retry() },
        })}
      />
    );
  }
  return (
    <NotBuiltScreen
      icon={icon}
      titleId="loading.title"
      bodyId="loading.body"
      {...(testID !== undefined && { testID })}
    />
  );
}
