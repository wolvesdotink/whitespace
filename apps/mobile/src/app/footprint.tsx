import { type FootprintReader, FootprintScreen } from "../footprint/FootprintScreen";
import { parseUsagePage } from "../footprint/store";
import type { AccountApi } from "../session/controller";
import { useAccountApi } from "../session/SessionProvider";

/**
 * Your footprint: what the signed-in account stored and what was served from
 * it, per day, with a sum. The route is protected by `withAccount` in the
 * layout; a signed-out device is led away.
 */
export default function FootprintRoute() {
  const api = useAccountApi();
  if (api === null) return null;
  return <FootprintScreen key={api.account} read={readerOf(api)} />;
}

function readerOf(api: AccountApi): FootprintReader {
  return async (cursor) => {
    try {
      const answer = await api.readUsage(cursor);
      if (!answer.ok) return answer;
      const parsed = parseUsagePage(answer.value, cursor);
      if (!parsed.ok) return parsed;
      const { days, next } = parsed.value;
      return { ok: true, value: { items: days, nextCursor: next } };
    } catch {
      return { ok: false, problem: { kind: "unexpected" } };
    }
  };
}
