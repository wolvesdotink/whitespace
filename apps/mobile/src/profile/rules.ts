// The profile rules the app can check before it asks the hub, so a person
// sees a mistake at once. The hub checks everything again and has the last
// word (crates/modules/profiles/README.md).

import { graphemes } from "@whitespace/ui";
import type { FieldCode, ProfileField } from "../session/problems";

export const HANDLE_MIN = 3;
export const HANDLE_MAX = 30;
export const NAME_MAX = 60;
export const BIO_MAX = 300;
export const BIO_MAX_LINE_BREAKS = 5;

export type FieldError = { field: ProfileField; code: FieldCode };

/** The handle as the hub stores it: trimmed and in lowercase. */
export function normalizeHandle(handle: string): string {
  return handle.trim().toLowerCase();
}

export function checkHandle(handle: string): FieldCode | null {
  const value = normalizeHandle(handle);
  if (value.length < HANDLE_MIN) return "too_short";
  if (value.length > HANDLE_MAX) return "too_long";
  if (!/^[a-z0-9](?:[a-z0-9_.]*[a-z0-9])?$/.test(value) || value.includes("..")) {
    return "invalid_format";
  }
  return null;
}

export function checkName(name: string): FieldCode | null {
  const value = name.replace(/^ +| +$/g, "");
  if (value === "") return "too_short";
  if (graphemes(value).length > NAME_MAX) return "too_long";
  return null;
}

export function checkBio(bio: string): FieldCode | null {
  const value = bio.replace(/\r\n?/g, "\n").replace(/^[ \n]+|[ \n]+$/g, "");
  if (graphemes(value).length > BIO_MAX) return "too_long";
  if ((value.match(/\n/g) ?? []).length > BIO_MAX_LINE_BREAKS) return "too_many_line_breaks";
  return null;
}

/** The first rule each field breaks, before anything is sent. */
export function checkProfile(input: {
  handle: string;
  displayName: string;
  bio?: string;
}): FieldError[] {
  const errors: FieldError[] = [];
  const handle = checkHandle(input.handle);
  if (handle !== null) errors.push({ field: "handle", code: handle });
  const name = checkName(input.displayName);
  if (name !== null) errors.push({ field: "display_name", code: name });
  if (input.bio !== undefined) {
    const bio = checkBio(input.bio);
    if (bio !== null) errors.push({ field: "bio", code: bio });
  }
  return errors;
}
