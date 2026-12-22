import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { Section } from "../members/Section";
import {
  ADDRESS_REFUSALS,
  type Change,
  CONTACT_REFUSALS,
  ENTITY_REFUSALS,
  useRefusedField,
  WEBSITE_REFUSALS,
} from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { Organisation, WebsiteCode } from "./api";
import { CopyButton } from "./CopyButton";
import { organisationPageHref } from "./routes";
import { NoticeText } from "./WebsiteMark";

type PartProps = {
  api: AccountApi;
  page: Organisation;
  change: Change;
  /** Shows what a change made of the page. */
  edit: (edit: (current: Organisation) => Organisation) => void;
};

/**
 * What a member sees of the public page: the way to it once there is one,
 * and for an owner what makes it public, with what is still missing.
 */
export function PublicPart(props: PartProps) {
  const { page } = props;
  const intl = useIntl();
  const linkTo = useLinkTo();
  const start = useRef<FocusTarget>(null);
  const verified = page.verifiedAt !== null;
  const owner = page.role === "owner";
  if (!verified && !owner) return null;
  return (
    <Section title={intl.formatMessage({ id: "organisation.publicPage" })} start={start}>
      {verified ? (
        <>
          <Text>{intl.formatMessage({ id: "organisation.isPublic" })}</Text>
          <View style={{ flexDirection: "row" }}>
            <PillButton
              {...linkTo(organisationPageHref(page.id))}
              label={intl.formatMessage({ id: "organisation.seePublicPage" })}
            />
          </View>
        </>
      ) : (
        <View testID="organisation-missing">
          <Text>{intl.formatMessage({ id: "organisation.notPublic" })}</Text>
          {page.legalNotice === null && (
            <Text>{intl.formatMessage({ id: "organisation.missingNotice" })}</Text>
          )}
          {page.website === null && (
            <Text>{intl.formatMessage({ id: "organisation.missingWebsite" })}</Text>
          )}
          <Text>{intl.formatMessage({ id: "organisation.missingCheck" })}</Text>
        </View>
      )}
      {owner && (
        <>
          <NoticePanel {...props} />
          <WebsitePanel {...props} toStart={() => focus(start.current)} />
        </>
      )}
    </Section>
  );
}

function NoticePanel({ api, page, change, edit }: PartProps) {
  const intl = useIntl();
  // The form takes the place of its button, as a question does.
  const { confirming: editing, ask, cancel, trigger } = useConfirmation();
  const { legalNotice, verifiedAt } = page;
  return (
    <Panel gap="lg" testID="legal-notice">
      <Text variant="title" level={3}>
        {intl.formatMessage({ id: "organisation.notice" })}
      </Text>
      {editing ? (
        <NoticeForm
          page={page}
          change={change}
          warning={intl.formatMessage({
            id: verifiedAt === null ? "organisation.noticeWillShow" : "organisation.noticeShows",
          })}
          save={(notice) =>
            void change.run(
              () => api.organisations.setLegalNotice(page.id, notice),
              (saved) => {
                edit(() => saved);
                cancel();
                storesFor(api).announcer.say("organisation.noticeSaved");
              },
            )
          }
          cancel={() => {
            change.clear();
            cancel();
          }}
        />
      ) : (
        <>
          {legalNotice === null ? (
            <Text tone="muted">{intl.formatMessage({ id: "organisation.noticeWhat" })}</Text>
          ) : (
            <NoticeText notice={legalNotice} />
          )}
          <PillButton
            ref={trigger}
            label={intl.formatMessage({
              id: legalNotice === null ? "organisation.setNotice" : "organisation.changeNotice",
            })}
            onPress={ask}
            disabled={change.busy}
          />
        </>
      )}
    </Panel>
  );
}

function NoticeForm({
  page: { legalNotice },
  change,
  warning,
  save,
  cancel,
}: {
  page: Organisation;
  change: Change;
  /** Who will read the notice, before it is saved. */
  warning: string;
  save: (notice: NonNullable<Organisation["legalNotice"]>) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [entity, setEntity] = useState(legalNotice?.entity ?? "");
  const [address, setAddress] = useState(legalNotice?.address ?? "");
  const [contact, setContact] = useState(legalNotice?.contact ?? "");
  const entityField = useRefusedField(change, ENTITY_REFUSALS);
  const { ref } = entityField;
  useEffect(() => focus(ref.current), [ref]);
  const disabled = change.busy;
  return (
    <>
      <Text testID="notice-warning">{warning}</Text>
      <TextField
        {...entityField}
        testID="notice-entity"
        label={intl.formatMessage({ id: "organisation.noticeEntity" })}
        hint={intl.formatMessage({ id: "organisation.noticeEntityHint" })}
        value={entity}
        onChangeText={setEntity}
        disabled={disabled}
      />
      <TextField
        {...useRefusedField(change, ADDRESS_REFUSALS)}
        testID="notice-address"
        label={intl.formatMessage({ id: "organisation.noticeAddress" })}
        hint={intl.formatMessage({ id: "organisation.noticeAddressHint" })}
        value={address}
        onChangeText={setAddress}
        multiline
        disabled={disabled}
      />
      <TextField
        {...useRefusedField(change, CONTACT_REFUSALS)}
        testID="notice-contact"
        label={intl.formatMessage({ id: "organisation.noticeContact" })}
        hint={intl.formatMessage({ id: "organisation.noticeContactHint" })}
        value={contact}
        onChangeText={setContact}
        multiline
        disabled={disabled}
      />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.saveNotice" })}
        send={() => save({ entity, address, contact })}
        cancel={cancel}
        busy={disabled}
      />
    </>
  );
}

function FormButtons({
  label,
  send,
  cancel,
  busy,
}: {
  label: string;
  send: () => void;
  cancel: () => void;
  busy: boolean;
}) {
  const intl = useIntl();
  return (
    <Row>
      <PillButton
        label={intl.formatMessage({ id: "common.cancel" })}
        onPress={cancel}
        disabled={busy}
      />
      <PillButton label={label} onPress={send} disabled={busy} />
    </Row>
  );
}

function Row({ children }: { children: ReactNode }) {
  const theme = useTheme();
  return (
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>{children}</View>
  );
}

function WebsitePanel({
  api,
  page,
  change,
  edit,
  toStart,
}: PartProps & {
  /** Moves focus to the part's heading, once the page is public. */
  toStart: () => void;
}) {
  const intl = useIntl();
  const { organisations } = api;
  const { announcer } = storesFor(api);
  const { website, verifiedAt } = page;
  // The hub shows a code only to who names the website, so it is kept here.
  const [proof, setProof] = useState<WebsiteCode | null>(null);
  const [checking, setChecking] = useState(false);
  // The form closes also when the website changes, which takes focus to the code.
  const { confirming: naming, ask, cancel, trigger } = useConfirmation(website);

  const name = (wanted: string) =>
    change.run(
      async (): Promise<Outcome<Pick<Organisation, "verifiedAt"> & WebsiteCode>> => {
        // Naming a website ends the verification of another one. So it may
        // go only over what the person saw, not over what another owner did
        // since the page was read.
        const read = await organisations.read(page.id);
        if (!read.ok) return read;
        const now = read.value;
        const same = now.website === wanted;
        if (
          !same &&
          (now.website !== website || (now.verifiedAt === null) !== (verifiedAt === null))
        ) {
          return { ok: false, problem: { kind: "organisation", code: "website_changed" } };
        }
        const named = await organisations.setWebsite(page.id, wanted);
        return named.ok
          ? { ok: true, value: { ...named.value, verifiedAt: same ? now.verifiedAt : null } }
          : named;
      },
      (named) => {
        setProof(named);
        edit((current) => ({
          ...current,
          website: named.website,
          verifiedAt: named.verifiedAt,
        }));
        if (named.website === website) cancel();
      },
    );
  const check = () =>
    change.run(
      async () => {
        setChecking(true);
        const answer = await organisations.checkWebsite(page.id);
        setChecking(false);
        return answer;
      },
      (checked) => {
        edit(() => checked);
        if (checked.verifiedAt === null) return;
        toStart();
        announcer.say("organisation.nowPublic");
      },
    );
  return (
    <Panel gap="lg" testID="organisation-website">
      <Text variant="title" level={3}>
        {intl.formatMessage({ id: "organisation.website" })}
      </Text>
      {website !== null && <Text selectable>{website}</Text>}
      <Text tone="muted">
        {verifiedAt === null
          ? intl.formatMessage({ id: "organisation.websiteWhat" })
          : intl.formatMessage(
              { id: "organisation.websiteVerified" },
              { date: intl.formatDate(new Date(verifiedAt * 1000), { dateStyle: "long" }) },
            )}
      </Text>
      {naming ? (
        <WebsiteForm
          verified={verifiedAt !== null}
          change={change}
          send={(wanted) => void name(wanted)}
          cancel={() => {
            change.clear();
            cancel();
          }}
        />
      ) : (
        <PillButton
          ref={trigger}
          label={intl.formatMessage({
            id: website === null ? "organisation.nameWebsite" : "organisation.changeWebsite",
          })}
          onPress={ask}
          disabled={change.busy}
        />
      )}
      {website !== null && verifiedAt === null && (
        <>
          {proof?.website === website ? (
            <Proof key={proof.code} proof={proof} />
          ) : (
            <PillButton
              label={intl.formatMessage({ id: "organisation.showCode" })}
              onPress={() => void name(website)}
              disabled={change.busy}
            />
          )}
          {page.legalNotice === null ? (
            <Text>{intl.formatMessage({ id: "organisations.error.noticeMissing" })}</Text>
          ) : (
            <>
              <Text>{intl.formatMessage({ id: "organisation.checkMeans" })}</Text>
              <PillButton
                label={intl.formatMessage({
                  id: checking ? "organisation.checking" : "organisation.check",
                })}
                onPress={() => void check()}
                disabled={change.busy}
              />
            </>
          )}
        </>
      )}
    </Panel>
  );
}

/** What to put where. It takes focus: it shows because the person asked for it. */
function Proof({ proof: { file, code } }: { proof: WebsiteCode }) {
  const intl = useIntl();
  const theme = useTheme();
  const start = useRef<FocusTarget>(null);
  useEffect(() => focus(start.current), []);
  return (
    <View style={{ gap: theme.space.md }} testID="website-code">
      <View ref={start} tabIndex={-1}>
        <Text>{intl.formatMessage({ id: "organisation.putCode" })}</Text>
      </View>
      <Text selectable>{code}</Text>
      <CopyButton text={code} copy="organisation.copyCode" share="organisation.shareCode" />
      <Text>{intl.formatMessage({ id: "organisation.putFile" })}</Text>
      <Text selectable>{file}</Text>
      <CopyButton text={file} copy="organisation.copyFile" share="organisation.shareFile" />
    </View>
  );
}

function WebsiteForm({
  verified,
  change,
  send,
  cancel,
}: {
  verified: boolean;
  change: Change;
  send: (website: string) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [typed, setTyped] = useState("");
  const { ref, ...field } = useRefusedField(change, WEBSITE_REFUSALS);
  useEffect(() => focus(ref.current), [ref]);
  return (
    <>
      {verified && <Text>{intl.formatMessage({ id: "organisation.websiteTakesDown" })}</Text>}
      <TextField
        {...field}
        ref={ref}
        testID="website-address"
        label={intl.formatMessage({ id: "organisation.websiteAddress" })}
        hint={intl.formatMessage({ id: "organisation.websiteHint" })}
        value={typed}
        onChangeText={setTyped}
        inputMode="url"
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        autoComplete="off"
        disabled={change.busy}
      />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.nameWebsite" })}
        send={() => send(typed)}
        cancel={cancel}
        busy={change.busy}
      />
    </>
  );
}
