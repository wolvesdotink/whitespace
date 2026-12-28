import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { useRead } from "../money/useRead";
import type { AccountApi } from "../session/controller";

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
  const read = useCallback(() => api.organisations.read(organisation), [api, organisation]);
  const [own] = useRead(read, false);
  return own?.ok ? <ActsFor name={own.value.name} /> : null;
}
