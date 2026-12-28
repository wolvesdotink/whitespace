import { useCallback, useMemo } from "react";
import { readSpeaker } from "../compose/voices";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import { readersOfProject } from "../places/pages";
import { PROJECTS_PATH } from "../projects/routes";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { type ProjectToTell, projectStoryKey } from "../state/storyDraft";
import { StoryWriter } from "./StoryWriter";

/** Reads the project and, for an organisation, whether the account can publish as it. */
async function readPlace(
  api: AccountApi,
  id: string,
  organisation: string | null,
): Promise<Outcome<ProjectToTell>> {
  const projects = organisation === null ? api.projects : api.projectsOf(organisation);
  const page = await projects.read(id);
  if (!page.ok) return page;
  // The hub takes nothing new in an archived project.
  if (page.value.archived) {
    return { ok: false, problem: { kind: "story_not_placed", why: "no_member" } };
  }
  const voice = organisation === null ? null : await readSpeaker(api, organisation);
  if (voice?.ok === false) return voice;
  const project = { id, name: page.value.name, readers: readersOfProject(page.value) };
  return { ok: true, value: { project, voice: voice?.value ?? null } };
}

/**
 * Writes a story for a project, by the account or by an organisation that is
 * in it. Each has a draft of its own, so that no story written for everyone
 * lands in a project, nor the other way round.
 */
export function ProjectStoryWriter({
  api,
  id,
  organisation,
}: {
  api: AccountApi;
  id: string;
  organisation: string | null;
}) {
  const leave = useLeave(PROJECTS_PATH);
  const read = useCallback(() => readPlace(api, id, organisation), [api, id, organisation]);
  return (
    <Opening testID="project-story" back={leave} read={read} loading="project.loading">
      {(to) => <Writer {...{ api, id, organisation, to, leave }} />}
    </Opening>
  );
}

function Writer({
  api,
  id,
  organisation,
  to,
  leave,
}: {
  api: AccountApi;
  id: string;
  organisation: string | null;
  to: ProjectToTell;
  leave: () => void;
}) {
  // Told once for each read: after it the hub's refusal can say more than the read did.
  const store = useMemo(
    () => storesFor(api).projectStories.of(projectStoryKey(id, organisation), to),
    [api, id, organisation, to],
  );
  return <StoryWriter api={api} project={{ store, leave }} />;
}
