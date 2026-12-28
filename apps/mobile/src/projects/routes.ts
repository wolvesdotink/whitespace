import type { Href } from "expo-router";

// As for organisations, the app's paths begin otherwise than the hub's.
export const PROJECTS_PATH = "/your-projects";
export const NEW_PROJECT_PATH = "/new-project";

/** The form that makes a project which `organisation` is to own. */
export function newProjectHref(organisation: string): Href {
  return { pathname: NEW_PROJECT_PATH, params: { organisation } };
}

/** The page of a public project, which everyone who is signed in can read, by id. */
export function projectPageHref(id: string): Href {
  return { pathname: "/project-page/[project]", params: { project: id } };
}

/** The form that reports the public page of a project, by id. */
export function reportProjectHref(id: string): Href {
  return { pathname: "/report/project/[project]", params: { project: id } };
}

/** The account's own posts in a project, by the project's id. */
export function projectPostsHref(id: string): Href {
  return { pathname: "/project-posts/[project]", params: { project: id } };
}

/** The posts of a project that only its members read, for the account or for `organisation`. */
export function membersPostsHref(id: string, organisation: string | null = null): Href {
  return {
    pathname: "/members-posts/[project]",
    params: { project: id, ...(organisation !== null && { organisation }) },
  };
}

/** Writes a story that shows in a project, by the account or by `organisation`. */
export function newProjectStoryHref(id: string, organisation: string | null = null): Href {
  return {
    pathname: "/new-story",
    params: { project: id, ...(organisation !== null && { organisation }) },
  };
}

/** One project as its members see it, for the account or for `organisation`. */
export function projectHref(id: string, organisation: string | null = null): Href {
  return {
    pathname: "/project/[project]",
    params: { project: id, ...(organisation !== null && { organisation }) },
  };
}
