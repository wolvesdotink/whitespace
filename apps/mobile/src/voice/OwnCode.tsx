import { Panel, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import type { AccountApi } from "../session/controller";

/**
 * The code of the person's own account, for whoever lets them post as an
 * organisation. Nothing shows until the device computed it.
 */
export function OwnCode({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const [code, setCode] = useState<string | null>(null);
  useEffect(() => {
    void api.voice.readOwnCode().then((answer) => answer.ok && setCode(answer.value));
  }, [api]);
  if (code === null) return null;
  return (
    <Panel gap="md" testID="own-code">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "voice.ownCode" })}
      </Text>
      <Text>{intl.formatMessage({ id: "voice.ownCodeWhat" })}</Text>
      <Text selectable testID="own-code-digits">
        {code}
      </Text>
    </Panel>
  );
}
