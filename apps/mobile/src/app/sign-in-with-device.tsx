import { useCallback } from "react";
import type { NewDeviceAsks } from "../approval/approval";
import { SignInByDevice } from "../approval/SignInByDevice";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";

/** Open only while this device holds no account, so it closes by itself once one is signed in. */
export default function SignInWithDeviceScreen() {
  const { actions } = useSession();
  const leave = useLeave("/sign-in");
  const signIn = useCallback((asks: NewDeviceAsks) => actions.signInByApproval(asks), [actions]);
  const codes = actions.codes();
  if (codes === null) return null;
  return <SignInByDevice codes={codes} onSignIn={signIn} onBack={leave} />;
}
