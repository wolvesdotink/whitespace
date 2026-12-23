import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { Section } from "../members/Section";
import { type Change, useRefusedField } from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { isPublic, type LegalNotice, type Organisation, type WebsiteCode } from "./api";
import { CopyButton } from "./CopyButton";
import { organisationPageHref } from "./routes";
import { NoticeText } from "./WebsiteMark";

/** What the parts an owner changes the page in take. */
export type PartProps = {
  api: AccountApi;
  page: Organisation;
  change: Change;
  /** Shows what a change made of the page. */
  edit: (edit: (current: Organisation) => Organisation) => void;
};

/**
 * What a member sees of the public page: the way to it once there is one,
 * that a moderator removed it, and for an owner what makes it public, with
 * what is still missing.
 */
export function PublicPart(props: PartProps) {
  const { page } = props;
  const intl = useIntl();
  const linkTo = useLinkTo();
  const start = useRef<FocusTarget>(null);
  const owner = page.role === "owner";
  if (!isPublic(page) && !owner && !page.pageRemoved) return null;
  return (
    <Section title={intl.formatMessage({ id: "organisation.publicPage" })} start={start}>
      {page.pageRemoved ? (
        <Text testID="organisation-removed">
          {intl.formatMessage({ id: "organisation.pageRemoved" })}
        </Text>
      ) : isPublic(page) ? (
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
  const { legalNotice } = page;
  const save = (notice: LegalNotice) =>
    change.run(
      () => api.organisations.setLegalNotice(page.id, notice),
      (saved) => {
        edit(() => saved);
        cancel();
        storesFor(api).announcer.say("organisation.noticeSaved");
      },
    );
  return (
    <Panel gap="lg" testID="legal-notice">
      <Text variant="title" level={3}>
        {intl.formatMessage({ id: "organisation.notice" })}
      </Text>
      {editing ? (
        <>
          <Warning
            testID="notice-warning"
            id={isPublic(page) ? "organisation.noticeShows" : "organisation.noticeWillShow"}
          />
          <NoticeForm
            notice={legalNotice ?? { entity: "", address: "", contact: "" }}
            change={change}
            save={(notice) => void save(notice)}
            cancel={cancel}
          />
        </>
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

/**
 * What a form will do to the public page. It takes focus when the form opens,
 * so a screen reader says it before the person comes to the first field.
 */
export function Warning({ id, testID }: { id: MessageId; testID: string }) {
  const intl = useIntl();
  const start = useRef<FocusTarget>(null);
  useEffect(() => focus(start.current), []);
  return (
    <View ref={start} tabIndex={-1} testID={testID}>
      <Text>{intl.formatMessage({ id })}</Text>
    </View>
  );
}

function NoticeForm({
  notice,
  change,
  save,
  cancel,
}: {
  notice: LegalNotice;
  change: Change;
  save: (notice: LegalNotice) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [typed, setTyped] = useState(notice);
  useUnloadGuard(
    typed.entity !== notice.entity ||
      typed.address !== notice.address ||
      typed.contact !== notice.contact,
  );
  const entity = useRefusedField(change, ["invalid_legal_entity"]);
  const address = useRefusedField(change, ["invalid_legal_address"]);
  const contact = useRefusedField(change, ["invalid_legal_contact"]);
  const field = (part: keyof LegalNotice) => ({
    testID: `notice-${part}`,
    label: intl.formatMessage({ id: `organisation.notice.${part}` }),
    hint: intl.formatMessage({ id: `organisation.noticeHint.${part}` }),
    value: typed[part],
    onChangeText: (text: string) => setTyped((now) => ({ ...now, [part]: text })),
    disabled: change.busy,
  });
  return (
    <>
      <TextField {...entity} {...field("entity")} />
      <TextField {...address} {...field("address")} multiline />
      <TextField {...contact} {...field("contact")} multiline />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.saveNotice" })}
        send={() => save(typed)}
        change={change}
        cancel={cancel}
      />
    </>
  );
}

/** The end of a form. Closing it also forgets why its last change failed. */
export function FormButtons({
  label,
  send,
  change,
  cancel,
}: {
  label: string;
  send: () => void;
  change: Change;
  cancel: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const close = () => {
    change.clear();
    cancel();
  };
  return (
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
      <PillButton
        label={intl.formatMessage({ id: "common.cancel" })}
        onPress={close}
        disabled={change.busy}
      />
      <PillButton label={label} onPress={send} disabled={change.busy} />
    </View>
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
      async (): Promise<
        Outcome<Pick<Organisation, "verifiedAt" | "pageRemoved"> & WebsiteCode>
      > => {
        // Naming a website ends the verification of another one. So it may
        // go only over what the person saw, not over what another owner did
        // since the page was read.
        const read = await organisations.read(page.id);
        if (!read.ok) return read;
        const now = read.value;
        // The hub leaves out the port that `https` has anyway.
        const same = now.website === wanted.replace(/:443$/, "");
        if (
          !same &&
          (now.website !== website || (now.verifiedAt === null) !== (verifiedAt === null))
        ) {
          return { ok: false, problem: { kind: "organisation", code: "website_changed" } };
        }
        const named = await organisations.setWebsite(page.id, wanted);
        return named.ok
          ? {
              ok: true,
              value: {
                ...named.value,
                verifiedAt: same ? now.verifiedAt : null,
                pageRemoved: now.pageRemoved,
              },
            }
          : named;
      },
      (named) => {
        setProof(named);
        edit((current) => ({
          ...current,
          website: named.website,
          verifiedAt: named.verifiedAt,
          pageRemoved: named.pageRemoved,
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
        if (!isPublic(checked)) return;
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
          shown={isPublic(page)}
          change={change}
          send={(wanted) => void name(wanted)}
          cancel={cancel}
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
              {!page.pageRemoved && (
                <Text>{intl.formatMessage({ id: "organisation.checkMeans" })}</Text>
              )}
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
  shown,
  change,
  send,
  cancel,
}: {
  shown: boolean;
  change: Change;
  send: (website: string) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [typed, setTyped] = useState("");
  useUnloadGuard(typed !== "");
  const { ref, ...field } = useRefusedField(change, ["invalid_website"]);
  useEffect(() => {
    if (!shown) focus(ref.current);
  }, [shown, ref]);
  return (
    <>
      {shown && <Warning testID="website-warning" id="organisation.websiteTakesDown" />}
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
        change={change}
        cancel={cancel}
      />
    </>
  );
}
