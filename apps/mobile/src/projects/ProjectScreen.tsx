import type { MessageId } from "@whitespace/i18n";
import { useCallback, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import type { AskedAction } from "../members/AskedActions";
import { managesPage } from "../members/api";
import type { HandOver } from "../members/MemberPanel";
import { MemberScreen, type Tools } from "../members/MemberScreen";
import { PROJECTS_OFFERED, VOICES_OFFERED } from "../members/offered";
import { Section } from "../members/Section";
import { PageFollowers, WayToPage } from "../members/WayToPage";
import { getsMoney, ProjectMoney } from "../money/ProjectMoney";
import { edits } from "../organisations/voiceMenu";
import { projectStoriesHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { Announcer } from "../state/announcer";
import { OpenStories, ProjectStoriesLink, useProjectHasStories } from "../stories/StoriesLink";
import type { OwnersActs, Project, ProjectEntry, ProjectsApi, Role } from "./api";
import { NamedPeople } from "./NamedPeople";
import { actingOffers, editsWords, invites, offers, ROLE_WORDS } from "./roles";
import {
  membersPostsHref,
  newProjectStoryHref,
  PROJECTS_PATH,
  projectPageHref,
  projectPostsHref,
} from "./routes";

const WORDS = {
  loading: "project.loading",
  gone: "projects.error.gone",
  left: "organisation.left",
} as const;

const HAND_OVER: HandOver<Role> = {
  role: "owner",
  leaves: "admin",
  question: "project.handOverConfirm",
  confirm: "project.handOver",
  done: "project.handedOver",
};

const HAND_OVER_FOR_ORGANISATION: HandOver<Role> = {
  ...HAND_OVER,
  question: "projects.acting.handOverConfirm",
  done: "projects.acting.handedOver",
};

/**
 * What the owner of a project that is not archived decides about all of it:
 * to archive it, and to announce that it goes public or to call that off.
 */
function ownersActions(
  requests: OwnersActs & Pick<ProjectsApi, "read">,
  { id, name, isPrivate, publicAt, publicIsFinal, publicWithPart, pageDown }: Project,
  { change, update, edit, toNote }: Tools<ProjectEntry, Project>,
  announcer: Announcer,
): readonly AskedAction[] {
  /** Sends a change and shows what the hub makes of the project. */
  const run = (send: () => Promise<Outcome<Project>>, said: MessageId) =>
    change.run(send, (now) => {
      edit(() => now);
      update((current) => ({ ...current, archived: now.archived }));
      toNote();
      announcer.say(said, { name: isolate(name) });
    });
  // It may have gone public while this screen was open, so the page is read again.
  const archive = async () => {
    const done = await requests.archive(id);
    return done.ok ? requests.read(id) : done;
  };
  const announced = isPrivate && !pageDown && publicAt !== null;
  const publication: readonly AskedAction[] =
    !isPrivate || pageDown || publicIsFinal
      ? []
      : announced
        ? [
            {
              label: "project.callOff",
              question: publicWithPart
                ? "project.callOffWithPartConfirm"
                : "project.callOffConfirm",
              act: () => run(() => requests.callOff(id), "project.calledOff"),
            },
          ]
        : PROJECTS_OFFERED
          ? [
              {
                label: "project.announce",
                question: "project.announceConfirm",
                act: () => run(() => requests.announce(id), "project.announcedNow"),
              },
            ]
          : [];
  return [
    {
      label: "project.archive",
      question: !isPrivate
        ? "project.archivePublicConfirm"
        : announced
          ? publicIsFinal
            ? "project.archiveFinalConfirm"
            : "project.archiveAnnouncedConfirm"
          : "project.archiveConfirm",
      act: () => run(archive, "project.archivedNow"),
    },
    ...publication,
  ];
}

/** Who sees the project, from when on, and that it is archived, to a member or to who is `acting` for one. */
function note(
  {
    archived,
    isPrivate,
    publicAt,
    publicIsFinal,
    publicWithPart,
    partFrom,
    pageRemoved,
    pageDown,
  }: Project,
  intl: IntlShape,
  acting = false,
): string {
  const seen = pageRemoved
    ? "project.pageRemoved"
    : pageDown
      ? "project.pageDown"
      : !isPrivate
        ? "project.isPublic"
        : publicAt === null
          ? "project.private"
          : publicIsFinal
            ? "project.announcedFinal"
            : "project.announced";
  const ids: MessageId[] = !archived
    ? [seen]
    : seen === "project.private"
      ? ["project.archived"]
      : [seen, "project.archived"];
  const isAnnounced = seen === "project.announced" || seen === "project.announcedFinal";
  if (isAnnounced && acting) ids[0] = "projects.acting.announced";
  else if (isAnnounced && PROJECTS_OFFERED) ids.splice(1, 0, "project.announcedPosts");
  if (publicWithPart) ids.push(partFrom === null ? "project.withPart" : "project.withPartFrom");
  const day = (at: number | null) => new Date((at ?? 0) * 1000);
  const values = { date: day(publicAt), from: day(partFrom) };
  return ids.map((id) => intl.formatMessage({ id }, values)).join(" ");
}

/** The ways to what stands in the project, for whoever acts for `organisation`. Without one there is no heading. */
function ActingPosts({
  api,
  id,
  organisation,
  isPrivate,
  writes,
}: {
  api: AccountApi;
  id: string;
  organisation: string;
  isPrivate: boolean;
  /** Whether the account may send a story there for the organisation. */
  writes: boolean;
}) {
  const intl = useIntl();
  const hasStories = useProjectHasStories(api, id, true, organisation);
  if (!isPrivate && !hasStories && !writes) return null;
  return (
    <Section title={intl.formatMessage({ id: "project.posts" })}>
      {isPrivate && (
        <WayToPage
          href={membersPostsHref(id, organisation)}
          label={intl.formatMessage({ id: "membersPosts.title" })}
        />
      )}
      {hasStories && <OpenStories href={projectStoriesHref(id, organisation)} />}
      {writes && (
        <WayToPage
          href={newProjectStoryHref(id, organisation)}
          label={intl.formatMessage({ id: "storyWriter.title" })}
        />
      )}
    </Section>
  );
}

/** One project as its members see it, or as `organisation` does, for which the account acts. */
export function ProjectScreen({
  api,
  id,
  organisation = null,
}: {
  api: AccountApi;
  id: string;
  organisation?: string | null;
}) {
  return organisation === null ? (
    <OwnProjectScreen api={api} id={id} />
  ) : (
    <ActingProjectScreen api={api} id={id} organisation={organisation} />
  );
}

/**
 * The project in the name of an organisation. Whoever acts for it does here
 * what an admin does. Its owners and admins also name who else does, and
 * where the organisation is the owner, they do what an owner does. The
 * organisation leaves in the list of its projects.
 */
function ActingProjectScreen({
  api,
  id,
  organisation,
}: {
  api: AccountApi;
  id: string;
  organisation: string;
}) {
  const intl = useIntl();
  const leave = useLeave(PROJECTS_PATH);
  const read = useCallback(() => api.organisations.read(organisation), [api, organisation]);
  const [requests] = useState(() => api.projectsOf(organisation));
  const { projects, announcer } = storesFor(api);
  return (
    <Opening testID="project" back={leave} read={read} loading="project.loading">
      {(page) => (
        <MemberScreen<Role, ProjectEntry, Project>
          api={api}
          id={id}
          kind="project"
          requests={requests}
          acting={{ account: organisation, name: page.name }}
          lists={projects}
          words={WORDS}
          roles={ROLE_WORDS}
          invites={invites}
          offers={actingOffers(managesPage(page))}
          handOver={HAND_OVER_FOR_ORGANISATION}
          getsMoney={(account) => getsMoney(api.money.splitOf(organisation), id, account)}
          note={(project, intl) => note(project, intl, true)}
          pictured={editsWords}
          editable={wordsShow}
          part={({ isPrivate, archived }, change) => (
            <>
              {PROJECTS_OFFERED && (
                <ActingPosts
                  {...{ api, id, organisation, isPrivate }}
                  writes={VOICES_OFFERED && edits(page.role) && !archived}
                />
              )}
              {!isPrivate && (
                <Section title={intl.formatMessage({ id: "organisation.publicPage" })}>
                  <WayToPage href={projectPageHref(id)} />
                </Section>
              )}
              {managesPage(page) && (
                <NamedPeople
                  api={api}
                  project={id}
                  organisation={page}
                  archived={archived}
                  change={change}
                />
              )}
            </>
          )}
          actions={(project, tools) =>
            managesPage(page) && project.role === "owner" && !project.archived
              ? ownersActions(requests, project, tools, announcer)
              : []
          }
        />
      )}
    </Opening>
  );
}

/** Who will see new words, for whoever may change them. */
const wordsShow = (page: Project) =>
  !editsWords(page) ? null : page.isPrivate ? "project.wordsShow" : "organisation.wordsShow";

/**
 * One project as its members see it. It has one owner, who may leave only
 * after handing it over or archiving it: asked to leave, the app says so
 * and leads to the members, with the button that archives beside it.
 */
function OwnProjectScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const { projects, announcer } = storesFor(api);
  const actions = (
    project: Project,
    tools: Tools<ProjectEntry, Project>,
  ): readonly AskedAction[] => {
    const { role, archived, isPrivate } = project;
    const { leave, toMembers } = tools;
    const label = "project.leave";
    if (archived) return [{ label, question: "project.leaveArchivedConfirm", act: leave }];
    if (role !== "owner")
      return [
        {
          label,
          question: isPrivate ? "project.leaveConfirm" : "project.leavePublicConfirm",
          act: leave,
        },
      ];
    return [
      { label, question: "project.ownerStays", goTo: "project.toMembers", act: toMembers },
      ...ownersActions(api.projects, project, tools, announcer),
    ];
  };
  return (
    <MemberScreen<Role, ProjectEntry, Project>
      api={api}
      id={id}
      kind="project"
      requests={api.projects}
      lists={projects}
      words={WORDS}
      roles={ROLE_WORDS}
      invites={invites}
      offers={offers}
      handOver={HAND_OVER}
      getsMoney={(account) => getsMoney(api.money, id, account)}
      note={note}
      pictured={editsWords}
      editable={wordsShow}
      part={({ isPrivate, archived }) => (
        <>
          {PROJECTS_OFFERED && (
            <Section title={intl.formatMessage({ id: "project.posts" })}>
              {!archived && (
                <WayToPage
                  href={newProjectStoryHref(id)}
                  label={intl.formatMessage({ id: "storyWriter.title" })}
                />
              )}
              <ProjectStoriesLink api={api} project={id} member />
              {isPrivate && (
                <WayToPage
                  href={membersPostsHref(id)}
                  label={intl.formatMessage({ id: "membersPosts.title" })}
                />
              )}
              <WayToPage
                href={projectPostsHref(id)}
                label={intl.formatMessage({ id: "projectPosts.title" })}
              />
            </Section>
          )}
          {!isPrivate && (
            <Section title={intl.formatMessage({ id: "organisation.publicPage" })}>
              <WayToPage href={projectPageHref(id)} />
              <PageFollowers api={api} id={id} />
            </Section>
          )}
          <ProjectMoney api={api} project={id} />
        </>
      )}
      actions={actions}
    />
  );
}
