// The types of hubProxy.js, which Metro's config loads as CommonJS.

import type { IncomingMessage, ServerResponse } from "node:http";

/** The first path segment of every route in an API document. */
export function hubSegments(document: { paths: Record<string, unknown> }): string[];
/** A pattern for request paths that belong to the hub, from its API document. */
export function hubRoutes(document?: { paths: Record<string, unknown> }): RegExp;
/** Whether a request came from this machine. */
export function fromThisMachine(remoteAddress: string | undefined): boolean;
/** Whether a request's `Host` header names this machine. */
export function forThisMachine(host: string | undefined): boolean;
/** The hub to forward to, or `null` when `value` is empty. Throws for an address off this machine. */
export function hubTarget(value: string | undefined): URL | null;
/** A Connect-style middleware that forwards the hub's routes to `target`. */
export function forwardToHub(
  target: URL,
  routes?: RegExp,
): (request: IncomingMessage, response: ServerResponse, next: () => void) => void;
