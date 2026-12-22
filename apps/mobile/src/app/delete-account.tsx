import { DeleteScreen } from "../account/DeleteScreen";
import { useSession } from "../session/SessionProvider";

/**
 * Deletes the signed-in account. Once the hub took the deletion, the
 * session is signed out and onboarding shows the signed-out screen.
 */
export default function DeleteAccountScreen() {
  const { state, actions } = useSession();
  if (state.status !== "signed_in") return null;
  return (
    <DeleteScreen
      key={state.record}
      state={state}
      onDelete={(phrase) => void actions.deleteAccount(phrase)}
    />
  );
}
