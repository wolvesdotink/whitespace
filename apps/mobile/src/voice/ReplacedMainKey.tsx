import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { ChangeNotice, useChange } from "../members/useChange";
import type { PublicPage } from "../organisations/api";
import type { AccountApi, Outcome } from "../session/controller";
import { dateOf } from "../statements/sentences";
import type { ReplacedMainKey as Replaced } from "./api";
import { CompareMainKey } from "./CompareMainKey";
import { MainKeyQuestion } from "./MainKeyQuestion";

/**
 * On the public page of an organisation that replaced a lost main key. Whoever
 * follows it or belongs to it is asked once, since their device knows the old
 * one. Everybody else, and who answered, reads when it was replaced and can
 * compare. A look that failed says so, or the page would look as if nothing
 * was replaced.
 */
export function ReplacedMainKey({
  api,
  id,
  page: { name, website },
  onAgreed,
}: {
  api: AccountApi;
  id: string;
  page: Pick<PublicPage, "name" | "website">;
  /** The posts that need the new main key verify now. */
  onAgreed: () => void;
}) {
  const intl = useIntl();
  const [replaced, setReplaced] = useState<Outcome<Replaced> | null>(null);
  const [open, setOpen] = useState(false);
  const start = useRef<FocusTarget>(null);
  const read = useCallback(async () => setReplaced(await api.voice.readReplaced(id)), [api, id]);
  useEffect(() => void read(), [read]);
  const change = useChange(() => void read());
  if (replaced === null) return null;
  const from = isolate(name);
  if (!replaced.ok) {
    const label = intl.formatMessage({ id: "common.tryAgain" });
    return (
      <Panel gap="md" testID="main-key-unknown">
        <Text>{intl.formatMessage({ id: "mainKey.notLooked" }, { from })}</Text>
        <ProblemNotice problem={replaced.problem} action={{ label, onPress: () => void read() }} />
      </Panel>
    );
  }
  const { asked, last } = replaced.value;
  if (asked === null && last === null) return null;
  return (
    <View ref={start} tabIndex={-1} testID="main-key-part">
      {asked !== null ? (
        <MainKeyQuestion
          api={api}
          id={id}
          from={from}
          website={website}
          asked={asked}
          change={change}
          start={start}
          onDone={read}
          onAgreed={onAgreed}
        />
      ) : (
        last !== null && (
          <Panel gap="md" testID="main-key-replaced">
            <Text>
              {intl.formatMessage({ id: "mainKey.replacedOn" }, { from, date: dateOf(last.at) })}
            </Text>
            {open ? (
              <>
                <Text>{intl.formatMessage({ id: "mainKey.replacedCheck" }, { from })}</Text>
                <CompareMainKey code={last.code} from={from} website={website} />
              </>
            ) : (
              <PillButton
                label={intl.formatMessage({ id: "organisation.showCode" })}
                onPress={() => {
                  setOpen(true);
                  focus(start.current);
                }}
              />
            )}
          </Panel>
        )
      )}
      <ChangeNotice change={change} />
    </View>
  );
}
