import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { newCreationKey } from "../members/CreateScreen";
import { ChangeNotice, useChange } from "../members/useChange";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { HandleNotice } from "../people/HandleNotice";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText, type PublicProfile } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { askHref, REQUESTS_PATH } from "./routes";
import { isTooLong } from "./termsDraft";

/** The most characters the hub takes (crates/modules/collaborations/README.md). */
const MOST = { title: 100, brief: 2000 } as const;

/** The way from an account's page to the form, for whom the hub says that this account can ask. */
export function AskLink({ api, profile }: { api: AccountApi; profile: PublicProfile }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { account, handle } = profile;
  const read = useCallback(() => api.collaborations.readMayAsk(account), [api, account]);
  const [mayAsk] = useRead(read, false);
  if (!mayAsk?.ok || !mayAsk.value) return null;
  // In a row of its own, so that it moves no other control when the answer comes.
  return (
    <View style={{ width: "100%", alignItems: "flex-start" }}>
      <PillButton
        {...linkTo(askHref(handle))}
        label={intl.formatMessage({ id: "collaborations.ask.open" })}
      />
    </View>
  );
}

/** Asks the account with `handle` to work together. */
export function AskScreen({ api, handle }: { api: AccountApi; handle: string }) {
  const leave = useLeave();
  const read = useCallback(() => api.readProfileByHandle(handle), [api, handle]);
  const [answer, again] = useRead(read, false);
  if (answer?.ok && answer.value !== null) return <AskForm api={api} profile={answer.value} />;
  return (
    <ActionScreen testID="ask" back={leave}>
      <Panel gap="lg">
        <HandleNotice {...{ answer, handle, again }} />
      </Panel>
    </ActionScreen>
  );
}

/**
 * The form. As in `CreateScreen`, one creation key keeps a second send after a
 * lost answer from asking twice, and the fields stay locked until an answer
 * says that nothing was sent.
 */
function AskForm({ api, profile }: { api: AccountApi; profile: PublicProfile }) {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave();
  const { announcer, requestsSent } = storesFor(api);
  const [creationKey] = useState(newCreationKey);
  const [typed, setTyped] = useState({ title: "", brief: "" });
  useUnloadGuard(typed.title !== "" || typed.brief !== "");
  // The answer can arrive after the person went back. Then it opens nothing.
  const open = useRef(false);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);
  const change = useChange(() => {});
  const { busy, failed } = change;
  const lost = failed !== null && failed.again !== null;
  const name = isolate(profile.display_name.trim() || `@${profile.handle}`);
  const ready = (["title", "brief"] as const).every(
    (field) => constructText(typed[field]) !== "" && !isTooLong(typed[field], MOST[field]),
  );
  const send = () =>
    change.run(
      () => api.collaborations.sendRequest({ account: profile.account, ...typed, creationKey }),
      () => {
        announcer.say("collaborations.ask.said", { name });
        // The page it opens reads the list itself.
        if (open.current) router.replace(REQUESTS_PATH);
        else void requestsSent.refresh();
      },
    );
  const field = (of: keyof typeof MOST) => {
    const most = intl.formatMessage({ id: "collaborations.write.tooLong" }, { most: MOST[of] });
    return (
      <TextField
        testID={`ask-${of}`}
        label={intl.formatMessage({ id: `collaborations.ask.${of}` })}
        value={typed[of]}
        onChangeText={(text) => setTyped({ ...typed, [of]: text })}
        {...(isTooLong(typed[of], MOST[of]) ? { error: most } : { hint: most })}
        {...(of === "brief" ? { multiline: true } : { autoComplete: "off" })}
        disabled={busy || lost}
      />
    );
  };
  return (
    <ActionScreen
      testID="ask"
      actions={
        <>
          <ChangeNotice change={change} />
          <PillButton
            label={intl.formatMessage({ id: "common.cancel" })}
            onPress={leave}
            disabled={busy}
          />
          {!lost && (
            <PillButton
              variant="primary"
              label={intl.formatMessage({
                id: busy ? "collaborations.ask.sending" : "collaborations.ask.send",
              })}
              onPress={() => void send()}
              disabled={busy || !ready}
            />
          )}
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "collaborations.ask.heading" }, { name })}
        </Text>
        <Text>{intl.formatMessage({ id: "collaborations.ask.intro" }, { name })}</Text>
        {field("title")}
        {field("brief")}
        <Text testID="ask-readers">
          {intl.formatMessage({ id: "collaborations.ask.readers" }, { name })}
        </Text>
        {lost && <Text>{intl.formatMessage({ id: "collaborations.ask.lost" })}</Text>}
      </Panel>
    </ActionScreen>
  );
}
