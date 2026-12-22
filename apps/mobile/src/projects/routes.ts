import type { Href } from "expo-router";

// As for organisations, the app's paths begin otherwise than the hub's.
export const PROJECTS_PATH = "/your-projects";
export const NEW_PROJECT_PATH = "/new-project";

/** One project, by id. */
export function projectHref(id: string): Href {
  return { pathname: "/project/[project]", params: { project: id } };
}
