/** What `connect-src` names for the hub of `hubUrl` and, if given, the operations service of `opsUrl`. */
export function connectOrigins(hubUrl: string, opsUrl?: string): string;
/** Fills the content security policy of the export in `dir` for `hubUrl` and, if given, `opsUrl`. */
export function writePolicy(dir: string, hubUrl: string, opsUrl?: string): void;
