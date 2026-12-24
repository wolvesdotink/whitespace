import { publicCosts } from "../costs/store";
import { FootprintScreen } from "../footprint/FootprintScreen";
import { parseUsagePage } from "../footprint/store";
import { useAccountApi } from "../session/SessionProvider";

/**
 * Your footprint: what the signed-in account stored and what was served from
 * it, per day, with a sum. The route is protected by `withAccount` in the
 * layout; a signed-out device is led away.
 */
export default function FootprintRoute() {
  const api = useAccountApi();
  if (api === null) return null;
  return (
    <FootprintScreen
      key={api.account}
      readNode={api.readNode}
      read={async (before) => {
        const answer = await api.readUsage(before);
        return answer.ok ? parseUsagePage(answer.value, before) : answer;
      }}
      costs={publicCosts()}
    />
  );
}
