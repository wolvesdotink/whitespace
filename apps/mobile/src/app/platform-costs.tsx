import { CostsScreen } from "../costs/CostsScreen";
import { publicCosts } from "../costs/store";

/**
 * The platform's costs per month. Public: open to everyone, signed in or
 * not, during onboarding too, and its address works on its own.
 */
export default function CostsRoute() {
  return <CostsScreen store={publicCosts()} />;
}
