import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { DEVICES_PATH } from "../devices/devices";
import { isolate } from "../i18n/isolate";
import { type Change, ChangeNotice, useChange } from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Organisation } from "../organisations/api";
import { CodePlaces } from "../organisations/CodePlaces";
import {
  organisationDevicesHref,
  organisationHref,
  organisationPostsHref,
} from "../organisations/routes";
import { nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf, storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { canShutOut, type MainKeyChange, type Voice } from "./api";
import { MainKeyQuestion } from "./MainKeyQuestion";
import { mainKeyPlaces } from "./mainKeyPlaces";

type Shown = {
  readonly page: Organisation;
  /** What only its owners and admins read, or `null` for everybody else. */
  readonly keys: {
    readonly voice: Voice;
    readonly changes: readonly MainKeyChange[];
    readonly bylines: ReadonlyMap<string, Byline>;
  } | null;
};

async function readShown(api: AccountApi, id: string): Promise<Outcome<Shown>> {
  const read = await api.organisations.read(id);
  if (!read.ok) return read;
  const page = read.value;
  if (page.role !== "owner" && page.role !== "admin") {
    return { ok: true, value: { page, keys: null } };
  }
  // A device without the old main key hears of a new one only if it asks.
  const looked = await api.voice.lookAgain(id);
  if (!looked.ok) return looked;
  const voice = await api.voice.read(id);
  if (!voice.ok) return voice;
  const changes = voice.value.exists
    ? await api.voice.readMainKeyChanges(id)
    : { ok: true as const, value: [] };
  if (!changes.ok) return changes;
  const accounts = changes.value.flatMap(({ by }) => (by === null ? [] : [by]));
  const bylines = await bylinesOf(api, [...new Set(accounts)]);
  return {
    ok: true,
    value: { page, keys: { voice: voice.value, changes: changes.value, bylines } },
  };
}

/**
 * The main key of an organisation, for its owners and admins: who changed it
 * and when, and how an owner changes it, also when every owner lost it. The
 * notification of a change opens it.
 */
export function MainKeyScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(`/organisation/${id}`);
  const { announcer } = storesFor(api);
  const [shown, setShown] = useState<Outcome<Shown> | null>(null);
  const [overtaken, setOvertaken] = useState(false);
  const start = useRef<FocusTarget>(null);
  /** The change that the person sent, until the page shows how it ended. */
  const sent = useRef<"planned" | "lost" | null>(null);
  const read = useCallback(async () => setShown(await readShown(api, id)), [api, id]);
  useEffect(() => void read(), [read]);
  const change = useChange(() => void read());
  const { clear } = change;
  // The answer to a change can be lost, and the next look finds it through.
  // Then there is nothing left to try again.
  useEffect(() => {
    if (sent.current === null || !shown?.ok || shown.value.keys === null) return;
    const { page, keys } = shown.value;
    if (keys.voice.changing) return;
    if (canShutOut(page.role, keys.voice)) {
      announcer.say("mainKey.changed", { from: isolate(page.name) });
    } else if (sent.current === "planned") setOvertaken(true);
    sent.current = null;
    clear();
    focus(start.current);
  }, [shown, clear, announcer]);

  const body = () => {
    if (shown === null) {
      return <Text tone="muted">{intl.formatMessage({ id: "mainKey.loading" })}</Text>;
    }
    if (!shown.ok) {
      const { problem } = shown;
      const label = intl.formatMessage({ id: "common.tryAgain" });
      const again = () => {
        setShown(null);
        void read();
      };
      return (
        <>
          <ProblemNotice problem={problem} action={{ label, onPress: again }} />
          {problem.kind === "organisation" && problem.code === "not_found" && (
            <Text>{intl.formatMessage({ id: "mainKey.removed" })}</Text>
          )}
        </>
      );
    }
    const { page, keys } = shown.value;
    const from = isolate(page.name);
    const say = (message: MessageId) => intl.formatMessage({ id: message }, { from });
    if (keys === null) return <Text>{say("mainKey.notManaging")}</Text>;
    const { voice, changes, bylines } = keys;
    if (!voice.exists) return <Text>{say("voiceDevices.empty")}</Text>;
    const { asked } = voice;
    const owner = page.role === "owner";
    // An admin can have it from when they were an owner. The hub takes nothing from them.
    const has = canShutOut(page.role, voice);
    /** Changes the main key to the one with `code`, and says in the end whose it is now. */
    const send = (how: "planned" | "lost", code: string) => {
      sent.current = how;
      return change.run(
        () => api.voice.changeMainKey(id, how, code),
        (made) => {
          sent.current = null;
          setOvertaken(made === "other_owner");
          if (made === "done") announcer.say("mainKey.changed", { from });
          focus(start.current);
          void read();
        },
      );
    };
    /** With the old main key nothing has to show the code of the new one first. */
    const changePlanned = async () => {
      const next = await api.voice.readNextCode(id);
      return next.ok
        ? send("planned", next.value)
        : change.run(
            async () => next,
            () => {},
          );
    };
    return (
      <>
        <Text>{say("mainKey.intro")}</Text>
        {asked !== null && (
          <MainKeyQuestion
            api={api}
            id={id}
            from={from}
            website={page.website}
            asked={asked}
            change={change}
            start={start}
            onDone={read}
          />
        )}
        {has && changes[0] !== undefined && (
          <Part title={say("mainKey.after")} testID="main-key-after">
            <Text>{say("mainKey.afterPassOn")}</Text>
            <PillButton
              label={say("notifications.openOrganisation")}
              {...linkTo(organisationHref(id))}
            />
            <Text>{say("mainKey.afterRenew")}</Text>
            <PillButton label={say("voice.seeDevices")} {...linkTo(organisationDevicesHref(id))} />
            {changes[0].replacement && (
              <>
                <Text>{say("mainKey.afterPosts")}</Text>
                <PillButton
                  label={say("voicePosts.title")}
                  {...linkTo(organisationPostsHref(id))}
                />
              </>
            )}
          </Part>
        )}
        <Part title={say("mainKey.history")} testID="main-key-history">
          {changes.length === 0 && <Text>{say("mainKey.unchanged")}</Text>}
          {changes.map((entry) => {
            const { at, by, replacement } = entry;
            // Two can come in one second.
            const key = `${at} ${changes.indexOf(entry)}`;
            return (
              <Text key={key}>
                {intl.formatMessage(
                  { id: replacement ? "mainKey.replacedBy" : "mainKey.changedBy" },
                  {
                    date: dateOf(at),
                    name:
                      by === null
                        ? say("mainKey.deletedAccount")
                        : isolate(nameOf(bylines.get(by) ?? { kind: "unknown" }, intl)),
                  },
                )}
              </Text>
            );
          })}
        </Part>
        {changes.length > 0 && (
          <Part title={say("mainKey.nobody")} testID="main-key-nobody">
            <Text>{say("mainKey.nobodyOwn")}</Text>
            <PillButton label={say("devices.title")} {...linkTo(DEVICES_PATH)} />
            <Text>{say("mainKey.nobodyOther")}</Text>
            <Text>{say("mainKey.nobodyThen")}</Text>
          </Part>
        )}
        {!owner && <Text>{say("mainKey.onlyOwners")}</Text>}
        {owner && has && (
          <Part title={say("mainKey.change")} testID="main-key-change">
            <Text>{say("mainKey.has")}</Text>
            <Sure
              label={say("mainKey.change")}
              question={say("mainKey.changeConfirm")}
              change={change}
              onSure={changePlanned}
            />
          </Part>
        )}
        {owner && !has && (asked === null || asked.declined) && (
          <Lost
            api={api}
            page={page}
            from={from}
            overtaken={overtaken}
            changing={voice.changing}
            change={change}
            onCode={read}
            onSure={(code) => send("lost", code)}
          />
        )}
      </>
    );
  };
  return (
    <ActionScreen testID="main-key" back={leave} actions={<ChangeNotice change={change} />}>
      <View ref={start} tabIndex={-1} testID="main-key-title">
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "mainKey.title" })}
        </Text>
      </View>
      {body()}
    </ActionScreen>
  );
}

function Part({ title, testID, children }: { title: string; testID: string; children: ReactNode }) {
  return (
    <Panel gap="md" testID={testID}>
      <Text variant="title" level={2}>
        {title}
      </Text>
      {children}
    </Panel>
  );
}

/** A button that asks before it acts. */
function Sure({
  label,
  question,
  change,
  onSure,
}: {
  label: string;
  question: string;
  change: Change;
  onSure: () => Promise<boolean>;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, close, trigger } = useConfirmation(question);
  return confirming ? (
    <Confirm
      question={question}
      confirmLabel={label}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={() => void onSure().then(close)}
      onCancel={cancel}
      busy={change.busy}
      inScroll
    />
  ) : (
    <PillButton ref={trigger} label={label} onPress={ask} disabled={change.busy} />
  );
}

/**
 * What an owner does whose device does not have the main key: get it from
 * another owner, or put another in its place by means of the website. And what
 * is left to somebody who has neither.
 */
function Lost({
  api,
  page: { id, website, verifiedAt },
  from,
  overtaken,
  changing,
  change,
  onCode,
  onSure,
}: {
  api: AccountApi;
  page: Organisation;
  from: string;
  /** Whether another owner changed the main key while this device still had it. */
  overtaken: boolean;
  /** Whether this device still has a main key to put in the place of the old one. */
  changing: boolean;
  change: Change;
  /** The device made one. */
  onCode: () => Promise<unknown>;
  onSure: (code: string) => Promise<boolean>;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [made, setMade] = useState<string | null>(null);
  const code = changing ? made : null;
  const say = (message: MessageId) => intl.formatMessage({ id: message }, { from });
  const show = () =>
    change.run(
      () => api.voice.readNextCode(id),
      (next) => {
        setMade(next);
        void onCode();
      },
    );
  return (
    <>
      <Part title={say("mainKey.replace")} testID="main-key-lost">
        <Text>{say(overtaken ? "mainKey.overtaken" : "mainKey.hasNot")}</Text>
        <Text>{say("mainKey.replaceWhen")}</Text>
        {website === null || verifiedAt === null ? (
          <Text>{say("organisations.error.websiteUnproven")}</Text>
        ) : code === null ? (
          <PillButton
            label={say("organisation.showCode")}
            onPress={() => void show()}
            disabled={change.busy}
          />
        ) : (
          <>
            <CodePlaces proof={{ code, ...mainKeyPlaces(website) }}>
              <Text>{say("mainKey.codeHere")}</Text>
              <Text>{say("mainKey.fileFirst")}</Text>
            </CodePlaces>
            <Sure
              label={say("mainKey.replace")}
              question={say("mainKey.replaceConfirm")}
              change={change}
              onSure={() => onSure(code)}
            />
          </>
        )}
      </Part>
      <Part title={say("mainKey.noWebsite")} testID="main-key-no-website">
        <Text>{say("mainKey.noWebsiteMeans")}</Text>
        <Text>{say("mainKey.deleteMeans")}</Text>
        <PillButton
          label={say("notifications.openOrganisation")}
          {...linkTo(organisationHref(id))}
        />
      </Part>
    </>
  );
}
