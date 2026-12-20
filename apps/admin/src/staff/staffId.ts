// The staff id an owner hands a member at enrolment (staff protocol
// section 1): 32 lowercase hex digits.

/** A staff id in the hub's form. Only `parseStaffId` makes one. */
export type StaffId = string & { readonly __staffId: unique symbol };

/**
 * The staff id in `text`, or `null` if it is not 32 lowercase hex digits.
 * Spaces around it, as a copy from a message brings, are dropped; nothing
 * else is changed, so a value the hub would not take never leaves the page.
 */
export function parseStaffId(text: string): StaffId | null {
  const trimmed = text.trim();
  return isStaffId(trimmed) ? trimmed : null;
}

function isStaffId(text: string): text is StaffId {
  return /^[0-9a-f]{32}$/.test(text);
}
