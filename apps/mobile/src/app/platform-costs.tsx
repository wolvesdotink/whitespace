import { CostsScreen } from "../costs/CostsScreen";
import { publicCosts } from "../costs/store";
import { PLATFORM_PATH } from "../money/routes";
import { SupportLink } from "../money/SupportScreen";
import { useAccountApi } from "../session/SessionProvider";

/**
 * The platform's costs per month. Public: open to everyone, signed in or
 * not, during onboarding too, and its address works on its own. Somebody
 * signed in also finds the way to support the platform here.
 */
export default function CostsRoute() {
  const api = useAccountApi();
  const support = api && <SupportLink key={api.account} api={api} of={null} href={PLATFORM_PATH} />;
  return <CostsScreen store={publicCosts()} support={support} />;
}
