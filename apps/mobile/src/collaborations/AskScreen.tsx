import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { type Href, useRouter } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { ProblemNotice } from "../components/ProblemNotice";
import { useFormGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { newCreationKey } from "../members/CreateScreen";
import { ChangeNotice, useChange } from "../members/useChange";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { HandleNotice } from "../people/HandleNotice";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText } from "../session/controller";
import { pageRefusal } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { ActsFor } from "./ActsFor";
import { type Asker, askersOf } from "./askers";
import { ChooseFigures, NO_FIGURES } from "./Figures";
import { requestsPath } from "./routes";
import { isTooLong } from "./termsDraft";

/** The most characters the hub takes (crates/modules/collaborations/README.md). */
const MOST = { title: 100, brief: 2000 } as const;

/** The way from the page of `account` to the form at `href`, if this account can ask, or an organisation for which it acts. */
export function AskLink({ api, account, href }: { api: AccountApi; account: string; href: Href }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const read = useCallback(() => askersOf(api, account), [api, account]);
  const [askers] = useRead(read, false);
  if (!askers?.ok || askers.value.length === 0) return null;
  // In a row of its own, so that it moves no other control when the answer comes.
  return (
    <View style={{ width: "100%", alignItems: "flex-start" }}>
      <PillButton {...linkTo(href)} label={intl.formatMessage({ id: "collaborations.ask.open" })} />
    </View>
  );
}

/** Asks the account with `handle` to work together. */
export function AskScreen({ api, handle }: { api: AccountApi; handle: string }) {
  const leave = useLeave();
  const read = useCallback(() => api.readProfileByHandle(handle), [api, handle]);
  const [answer, again] = useRead(read, false);
  if (answer?.ok && answer.value !== null) {
    const { account, display_name, handle: current } = answer.value;
    return <AskForm api={api} account={account} name={display_name.trim() || `@${current}`} />;
  }
  return (
    <ActionScreen testID="ask" back={leave}>
      <Panel gap="lg">
        <HandleNotice {...{ answer, handle, again }} />
      </Panel>
    </ActionScreen>
  );
}

/** Asks the organisation `id` to work together. */
export function AskOrganisationScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const leave = useLeave();
  const read = useCallback(() => api.organisations.readPublicPage(id), [api, id]);
  const [answer, again] = useRead(read, false);
  if (answer?.ok) return <AskForm api={api} account={id} name={answer.value.name} />;
  return (
    <ActionScreen testID="ask" back={leave}>
      {answer === null || pageRefusal(answer.problem) === "not_found" ? (
        <Text aria-live="polite">
          {intl.formatMessage({
            id: answer === null ? "organisation.loading" : "organisationPage.missing",
          })}
        </Text>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void again(),
          }}
        />
      )}
    </ActionScreen>
  );
}

const ITSELF: Asker = { organisation: null, name: null };

/**
 * The form. It says for whom it asks, and lets the person choose if there is a
 * choice. As in `CreateScreen`, one creation key keeps a second send after a
 * lost answer from asking twice, and the fields stay locked until an answer
 * says that nothing was sent.
 */
function AskForm({
  api,
  account,
  name: plain,
}: {
  api: AccountApi;
  account: string;
  name: string;
}) {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave();
  const { announcer, requests } = storesFor(api);
  const [askers, askAgain] = useRead(
    useCallback(() => askersOf(api, account), [api, account]),
    false,
  );
  const [chosen, setChosen] = useState<Asker | null>(null);
  // With nobody who can ask the hub says why, once the person sends.
  const offered = askers?.ok && askers.value.length > 0 ? askers.value : [ITSELF];
  const by = chosen ?? offered[0] ?? ITSELF;
  const [creationKey] = useState(newCreationKey);
  const [typed, setTyped] = useState({ title: "", brief: "" });
  const [figures, setFigures] = useState(NO_FIGURES);
  const letGo = useFormGuard(typed.title !== "" || typed.brief !== "");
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
  const name = isolate(plain);
  const ready = (["title", "brief"] as const).every(
    (field) => constructText(typed[field]) !== "" && !isTooLong(typed[field], MOST[field]),
  );
  const send = () =>
    change.run(
      () =>
        api.collaborations
          .of(by.organisation)
          .sendRequest({ account, ...typed, figures, creationKey }),
      () => {
        announcer.say("collaborations.ask.said", { name });
        letGo();
        // The page it opens reads the list itself.
        if (open.current) router.replace(requestsPath(by.organisation));
        else void requests.of(by.organisation).sent.refresh();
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
              disabled={busy || !ready || !askers?.ok}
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
        {askers?.ok === false ? (
          <ProblemNotice
            problem={askers.problem}
            action={{
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void askAgain(),
            }}
          />
        ) : offered.length > 1 ? (
          <Choices question={intl.formatMessage({ id: "collaborations.ask.who" })} testID="ask-who">
            {offered.map((one) => (
              <PillButton
                key={one.organisation}
                label={one.name ?? intl.formatMessage({ id: "collaborations.write.you" })}
                variant={one === by ? "primary" : "outline"}
                active={one === by}
                onPress={() => {
                  setChosen(one);
                  // They were those of the other one.
                  setFigures(NO_FIGURES);
                }}
                disabled={busy || lost}
              />
            ))}
          </Choices>
        ) : (
          by.name !== null && <ActsFor name={by.name} />
        )}
        {field("title")}
        {field("brief")}
        <ChooseFigures
          {...{ api, figures }}
          organisation={by.organisation}
          onChange={setFigures}
          disabled={busy || lost}
        />
        <Text testID="ask-readers">
          {intl.formatMessage({ id: "collaborations.ask.readers" }, { name })}
        </Text>
        {lost && <Text>{intl.formatMessage({ id: "collaborations.ask.lost" })}</Text>}
      </Panel>
    </ActionScreen>
  );
}
