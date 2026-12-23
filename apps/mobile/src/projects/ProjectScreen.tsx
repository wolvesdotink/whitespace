import { isolate } from "../i18n/isolate";
import type { AskedAction } from "../members/AskedActions";
import type { HandOver } from "../members/MemberPanel";
import { MemberScreen, type Tools } from "../members/MemberScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { Project, ProjectEntry, Role } from "./api";
import { editsWords, invites, offers, ROLE_WORDS } from "./roles";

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

/**
 * One project as its members see it. It has one owner, who may leave only
 * after handing it over or archiving it: asked to leave, the app says so
 * and leads to the members, with the button that archives beside it.
 */
export function ProjectScreen({ api, id }: { api: AccountApi; id: string }) {
  const { projects, announcer } = storesFor(api);
  const actions = (
    { name, role, archived }: Project,
    { change, leave, update, toNote, toMembers }: Tools<ProjectEntry>,
  ): readonly AskedAction[] => {
    const label = "project.leave";
    if (archived) return [{ label, question: "project.leaveArchivedConfirm", act: leave }];
    if (role !== "owner") return [{ label, question: "project.leaveConfirm", act: leave }];
    const archive = () =>
      change.run(
        () => api.projects.archive(id),
        () => {
          update((current) => ({ ...current, archived: true }));
          toNote();
          announcer.say("project.archivedNow", { name: isolate(name) });
        },
      );
    return [
      { label, question: "project.ownerStays", goTo: "project.toMembers", act: toMembers },
      { label: "project.archive", question: "project.archiveConfirm", act: archive },
    ];
  };
  return (
    <MemberScreen<Role, ProjectEntry, Project>
      api={api}
      id={id}
      kind="project"
      requests={api.projects}
      entries={projects}
      words={WORDS}
      roles={ROLE_WORDS}
      invites={invites}
      offers={offers}
      handOver={HAND_OVER}
      note={({ archived }) => (archived ? "project.archived" : "project.private")}
      editable={(page) => (editsWords(page) ? "project.wordsShow" : null)}
      actions={actions}
    />
  );
}
