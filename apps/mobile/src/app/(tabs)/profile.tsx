import { NotBuiltScreen } from "../../components/NotBuiltScreen";
import { OwnProfileScreen } from "../../profile/OwnProfileScreen";
import type { Unavailable } from "../../session/environment-types";
import { useSession } from "../../session/SessionProvider";

const UNAVAILABLE = {
  native_binding: { titleId: "unavailable.nativeTitle", bodyId: "unavailable.nativeBody" },
  no_webassembly: { titleId: "unavailable.wasmTitle", bodyId: "unavailable.wasmBody" },
  core_failed: { titleId: "unavailable.coreTitle", bodyId: "unavailable.coreBody" },
  core_slow: { titleId: "unavailable.coreSlowTitle", bodyId: "unavailable.coreSlowBody" },
  no_storage: { titleId: "unavailable.storageTitle", bodyId: "unavailable.storageBody" },
  no_hub: { titleId: "unavailable.hubTitle", bodyId: "unavailable.hubBody" },
} as const satisfies Record<Unavailable, unknown>;

/**
 * The signed-in account's profile. Where this build cannot hold an account,
 * the tab says so and why, and the rest of the app works as before.
 */
export default function ProfileScreen() {
  const { state, actions } = useSession();
  if (state.status === "signed_in") return <OwnProfileScreen api={state.api} />;
  if (state.status === "unavailable") {
    return (
      <NotBuiltScreen
        icon="user"
        {...UNAVAILABLE[state.reason]}
        {...((state.reason === "core_failed" || state.reason === "core_slow") && {
          action: { labelId: "common.tryAgain", onPress: () => void actions.retry() },
        })}
      />
    );
  }
  // The session loads from this device in a moment. The tab bar and the
  // frame are already there.
  return <NotBuiltScreen icon="user" titleId="profile.title" bodyId="profile.body" />;
}
