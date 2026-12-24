// How the conversations read an answer of the hub: a refusal that the caller
// does not expect ends the call.

import { type ApiError, ApiProblem } from "@whitespace/api-client";

/** Ends a call because of the hub's answer. What was not done waits for the next one. */
export class Halt extends Error {
  readonly error: ApiError;

  constructor(error: ApiError) {
    super("the hub did not do it");
    this.error = error;
  }
}

/** What the hub answered instead, for a call that says so. */
export function errorOf(error: unknown): ApiError {
  if (error instanceof Halt) return error.error;
  throw error;
}

type Answer<T> =
  | { readonly ok: true; readonly data: T }
  | { readonly ok: false; readonly error: ApiError };

/** The problem that the hub answered with, or `null` if it did what it was asked. */
export function problem(answer: Answer<unknown>): ApiProblem | null {
  if (answer.ok) return null;
  if (answer.error instanceof ApiProblem) return answer.error;
  throw new Halt(answer.error);
}

/** What the hub answered, or `null` for a problem with one of `codes`. */
export function need<T>(answer: Answer<T>): T;
export function need<T>(answer: Answer<T>, ...codes: string[]): T | null;
export function need<T>(answer: Answer<T>, ...codes: string[]): T | null {
  if (answer.ok) return answer.data;
  if (codes.some((code) => problem(answer)?.is(code))) return null;
  throw new Halt(answer.error);
}
