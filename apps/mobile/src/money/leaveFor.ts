import { Linking, Platform } from "react-native";

/**
 * Leaves for a page of the provider: on the web in this tab, to which the
 * provider sends the browser back, on a phone in its browser. Answers whether
 * the phone opened it.
 */
export async function leaveFor(page: string): Promise<boolean> {
  keep(PART, undefined);
  return open(page);
}

async function open(page: string): Promise<boolean> {
  if (Platform.OS === "web") {
    window.location.assign(page);
    return true;
  }
  return Linking.openURL(page).then(
    () => true,
    () => false,
  );
}

const RECEIVER = "whitespace.receiving";
const PART = "whitespace.paying";

/** Keeps `value` in this tab until it closes, or with `undefined` drops it. */
function keep(name: string, value: string | undefined) {
  try {
    if (value === undefined) globalThis.sessionStorage?.removeItem(name);
    else globalThis.sessionStorage?.setItem(name, value);
  } catch {
    // A browser that keeps nothing shows the account's own page on the way back.
  }
}

function kept(name: string): string | undefined {
  try {
    return globalThis.sessionStorage?.getItem(name) ?? undefined;
  } catch {
    return undefined;
  }
}

/**
 * Leaves to set up receiving money, for `organisation` or, without one, for
 * the account itself. The provider sends every browser back to one address,
 * so this tab keeps for whom it left until it leaves again or closes.
 */
export function leaveToReceive(page: string, organisation?: string): Promise<boolean> {
  keep(RECEIVER, organisation);
  return leaveFor(page);
}

/** The organisation this tab left for last, if it did. */
export const leftFor = () => kept(RECEIVER);

/** What an organisation pays for by signed terms: a part, or the first month of a partnership. */
export type PaidPart = {
  readonly organisation: string;
  /** The request whose terms name it. */
  readonly request: string;
  /** The place of the part in the terms, from 0. */
  readonly at: number | "month";
};

/** Leaves to pay for `part`. The provider sends the browser back to the address for every payment. */
export function leaveToPay(page: string, { organisation, request, at }: PaidPart) {
  keep(PART, `${organisation}/${request}/${at}`);
  return open(page);
}

/** The part this tab left to pay for, if it was the last payment it left for. */
export function leftToPay(): PaidPart | undefined {
  const [organisation, request, at] = kept(PART)?.split("/") ?? [];
  return organisation && request
    ? { organisation, request, at: at === "month" ? at : Number(at) }
    : undefined;
}
