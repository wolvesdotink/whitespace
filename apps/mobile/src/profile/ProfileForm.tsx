import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useFormGuard } from "../compose/UnloadGuard";
import { LinksField, linesOf, linksFrom } from "../page/links";
import { PicturePart } from "../page/PicturePart";
import type { AccountApi, OwnProfile } from "../session/controller";
import { messageOf, type Problem, type ProfileField as Refusable } from "../session/problems";
import { pictureOf } from "../state/pictures";
import { checkProfile, normalizeHandle } from "./rules";

export type ProfileFormProps = {
  api: AccountApi;
  /** The profile as it is, to edit it, or nothing to make one. */
  initial?: OwnProfile | null;
  /** Shows the title, the bio and the links. Onboarding asks only for the handle and the name. */
  withBio: boolean;
  title: string;
  intro?: string;
  submitLabel: string;
  /** A second way out, such as cancelling the edit. */
  secondary?: { label: string; onPress: () => void };
  /** A way out for a problem the hub reported, such as signing out a device it no longer accepts. */
  problemAction?: (problem: Problem) => { label: string; onPress: () => void } | undefined;
  onSaved: (profile: OwnProfile) => void;
  testID?: string;
};

/** The legal notice has its form where a person sets up to receive money. */
type ProfileField = Exclude<Refusable, "legal_notice">;
type Errors = Partial<Record<ProfileField, Problem>>;

/** The hint at a field whose value a moderation decision removed. */
const REMOVED = {
  handle: "profileForm.error.handleRemoved",
  display_name: "profileForm.error.nameRemoved",
  bio: "profileForm.error.bioRemoved",
  links: "links.removed",
  title: "title.removed",
} as const satisfies Record<ProfileField, MessageId>;

/**
 * The handle, the display name and, when editing, the title, the bio and the links. It checks what it
 * can before it sends, then turns each refusal of the hub into a sentence
 * under the field it concerns, such as a handle that is taken. A value that a
 * moderation decision removed says so until the person changes it, and is not
 * sent, since the hub would refuse it and with it the other fields. The
 * picture is sent by itself, once there is a profile to show it on.
 */
export function ProfileForm({
  api,
  initial,
  withBio,
  title,
  intro,
  submitLabel,
  secondary,
  problemAction,
  onSaved,
  testID,
}: ProfileFormProps) {
  const intl = useIntl();
  const before: Readonly<Record<ProfileField, string>> = {
    handle: initial?.handle ?? "",
    display_name: initial?.display_name ?? "",
    bio: initial?.bio ?? "",
    links: linesOf(initial?.links),
    title: initial?.title ?? "",
  };
  const [handle, setHandle] = useState(before.handle);
  const [name, setName] = useState(before.display_name);
  const [bio, setBio] = useState(before.bio);
  const [links, setLinks] = useState(before.links);
  const [personTitle, setPersonTitle] = useState(before.title);
  const [picture, setPicture] = useState(initial?.picture ?? null);
  const [errors, setErrors] = useState<Errors>({});
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const letGo = useFormGuard(
    handle !== before.handle ||
      name !== before.display_name ||
      bio !== before.bio ||
      links !== before.links ||
      personTitle !== before.title,
  );

  const say = (field: ProfileField) => {
    const error = errors[field];
    if (error === undefined) return undefined;
    const { id, values } = messageOf(error);
    return intl.formatMessage({ id }, values);
  };

  const typed = { handle, display_name: name, bio, links, title: personTitle };
  /** Whether `field` still holds a value that a decision removed. */
  const isRemoved = (field: ProfileField) =>
    typed[field] === before[field] &&
    initial?.removed_fields.some((removed) => removed.field === field) === true;
  const hintOf = (field: ProfileField, hint: string) =>
    isRemoved(field) ? intl.formatMessage({ id: REMOVED[field] }) : hint;

  const submit = async () => {
    if (busy) return;
    const found = checkProfile({ handle, displayName: name, ...(withBio && { bio }) });
    setProblem(null);
    if (found.length > 0) {
      setErrors(
        Object.fromEntries(
          found.map(({ field, code }) => [field, { kind: "field", field, code } satisfies Problem]),
        ),
      );
      return;
    }
    setErrors({});
    setBusy(true);
    const saved = await api.saveProfile({
      ...(!isRemoved("handle") && { handle: normalizeHandle(handle) }),
      ...(!isRemoved("display_name") && { display_name: name }),
      ...(withBio && !isRemoved("bio") && { bio: bio.trim() === "" ? null : bio }),
      ...(withBio && !isRemoved("links") && { links: linksFrom(links) }),
      ...(withBio &&
        !isRemoved("title") && { title: personTitle.trim() === "" ? null : personTitle }),
    });
    setBusy(false);
    if (saved.ok) {
      letGo();
      onSaved(saved.value);
      return;
    }
    if (saved.problem.kind === "field") setErrors({ [saved.problem.field]: saved.problem });
    else setProblem(saved.problem);
  };

  const nextChange = initial?.next_handle_change_at;
  const handleHint =
    nextChange !== undefined && nextChange !== null
      ? intl.formatMessage(
          { id: "profileForm.handleHintUntil" },
          { date: new Date(nextChange * 1000) },
        )
      : intl.formatMessage({ id: "profileForm.handleHint" });
  const action = problem === null ? undefined : problemAction?.(problem);
  const handleError = say("handle");
  const nameError = say("display_name");
  const bioError = say("bio");
  const linksError = say("links");
  const titleError = say("title");

  return (
    <ActionScreen
      {...(testID !== undefined && { testID })}
      actions={
        <>
          {secondary !== undefined && <PillButton {...secondary} disabled={busy} />}
          <PillButton
            variant="primary"
            label={busy ? intl.formatMessage({ id: "profileForm.saving" }) : submitLabel}
            onPress={() => void submit()}
            disabled={busy}
          />
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="headline" role="heading">
          {title}
        </Text>
        {intro !== undefined && <Text tone="muted">{intro}</Text>}
        {withBio && initial != null && (
          <PicturePart
            api={api}
            page={api.account}
            name={initial.display_name}
            {...pictureOf(api.account, picture, true)}
            removed={
              picture === null && initial.removed_fields.some(({ field }) => field === "picture")
            }
            onChanged={setPicture}
          />
        )}
        <TextField
          testID="profile-handle"
          label={intl.formatMessage({ id: "profileForm.handle" })}
          value={handle}
          onChangeText={setHandle}
          hint={hintOf("handle", handleHint)}
          {...(handleError !== undefined && { error: handleError })}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          autoComplete="username-new"
          disabled={busy}
        />
        <TextField
          testID="profile-name"
          label={intl.formatMessage({ id: "profileForm.name" })}
          value={name}
          onChangeText={setName}
          hint={hintOf("display_name", intl.formatMessage({ id: "profileForm.nameHint" }))}
          {...(nameError !== undefined && { error: nameError })}
          autoComplete="name"
          disabled={busy}
        />
        {withBio && (
          <>
            <TextField
              testID="profile-title"
              label={intl.formatMessage({ id: "title.label" })}
              value={personTitle}
              onChangeText={setPersonTitle}
              hint={hintOf("title", intl.formatMessage({ id: "title.hint" }))}
              {...(titleError !== undefined && { error: titleError })}
              autoComplete="organization-title"
              disabled={busy}
            />
            <TextField
              testID="profile-bio"
              label={intl.formatMessage({ id: "profileForm.bio" })}
              value={bio}
              onChangeText={setBio}
              hint={hintOf("bio", intl.formatMessage({ id: "profileForm.bioHint" }))}
              {...(bioError !== undefined && { error: bioError })}
              multiline
              disabled={busy}
            />
            <LinksField
              testID="profile-links"
              value={links}
              onChangeText={setLinks}
              hint={isRemoved("links") ? intl.formatMessage({ id: REMOVED.links }) : undefined}
              {...(linksError !== undefined && { error: linksError })}
              disabled={busy}
            />
          </>
        )}
        {problem !== null && (
          <ProblemNotice problem={problem} {...(action !== undefined && { action })} />
        )}
      </Panel>
    </ActionScreen>
  );
}
