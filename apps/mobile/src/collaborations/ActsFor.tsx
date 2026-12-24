import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { useRead } from "../money/useRead";
import type { AccountApi, Outcome } from "../session/controller";

/** The name of `organisation`, for which the account acts. */
export async function nameOfOwn(api: AccountApi, organisation: string): Promise<Outcome<string>> {
  const answer = await api.organisations.read(organisation);
  return answer.ok ? { ok: true, value: answer.value.name } : answer;
}

/** Says for whom a page acts, so that nobody answers or signs for the wrong side. */
export function ActsFor({ name }: { name: string }) {
  const intl = useIntl();
  return (
    <Text testID="acts-for">
      {intl.formatMessage({ id: "collaborations.actsFor" }, { organisation: isolate(name) })}
    </Text>
  );
}

/** The same for `organisation` by id. Without its name the page has no answer from the hub either, and says why. */
export function ActsForOne({ api, organisation }: { api: AccountApi; organisation: string }) {
  const read = useCallback(() => nameOfOwn(api, organisation), [api, organisation]);
  const [name] = useRead(read, false);
  return name?.ok ? <ActsFor name={name.value} /> : null;
}
