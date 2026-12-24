import type { Href } from "expo-router";

// As for organisations, the app's paths begin otherwise than the hub's.
export const PROJECTS_PATH = "/your-projects";
export const NEW_PROJECT_PATH = "/new-project";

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

/** The posts of a project that only its members read, by the project's id. */
export function membersPostsHref(id: string): Href {
  return { pathname: "/members-posts/[project]", params: { project: id } };
}

/** One project as its members see it, by id. */
export function projectHref(id: string): Href {
  return { pathname: "/project/[project]", params: { project: id } };
}
