// The staff routes (crates/modules/staff/README.md, docs/protocol/staff.md)
// over the generated client, signed by a staff key. A `StaffClient` is not an
// `ApiClient`, so it cannot be handed to the account calls of this package,
// and it is made only from a `StaffSigner`, which no account's session gives.

import {
  type ApiClient,
  type ApiResult,
  type components,
  createApiClient,
  createOpsClient,
  type FetchFunction,
  type HttpMethod,
  type Operation,
  type OpsClient,
  type opsPaths,
  type PathsWith,
  type SignatureInput,
} from "@whitespace/api-client";
import type { StaffSigner } from "./core.ts";

/** A staff role, as the hub names it. */
export type StaffRole = components["schemas"]["Role"];

/** The answer of the generated client for one staff route. */
type Answer<M extends HttpMethod, P extends PathsWith<M>> = Promise<ApiResult<Operation<P, M>>>;

/** What a staff client is made from. */
interface StaffClientConfig {
  /** The base URL of the hub, or of the operations service, as for `createApiClient`. */
  readonly baseUrl: string;
  readonly signer: StaffSigner;
  readonly fetch?: FetchFunction;
  /** As for `createApiClient`: only for a development hub or service. */
  readonly allowCleartextSigning?: boolean;
}

/** The generated client's configuration for `config`, signing with its `StaffSigner`. */
function clientConfig(config: StaffClientConfig) {
  const { signer } = config;
  return {
    baseUrl: config.baseUrl,
    signer: (input: SignatureInput) => signer.sign(input),
    ...(config.fetch !== undefined && { fetch: config.fetch }),
    ...(config.allowCleartextSigning !== undefined && {
      allowCleartextSigning: config.allowCleartextSigning,
    }),
  };
}

function withSignal(signal: AbortSignal | undefined): { signal?: AbortSignal } {
  return signal === undefined ? {} : { signal };
}

/**
 * One call per staff route, each signed by `signer` as a staff request. Every
 * method answers what the generated client answers: `{ ok: true, data }`, or
 * `{ ok: false, error }` with the hub's code, such as `missing_permission`.
 * Staff ids are 32 lowercase hex digits, key ids 64, staff keys the text of
 * `StaffKey.verifyingKeyText`.
 */
export class StaffClient {
  readonly #client: ApiClient;

  constructor(config: StaffClientConfig) {
    this.#client = createApiClient(clientConfig(config));
  }

  /** `GET /staff/me`: the signer's staff id, roles and permissions. */
  me(signal?: AbortSignal): Answer<"get", "/staff/me"> {
    return this.#client.get("/staff/me", withSignal(signal));
  }

  /** `GET /staff/members`: every member, revoked ones too. */
  members(signal?: AbortSignal): Answer<"get", "/staff/members"> {
    return this.#client.get("/staff/members", withSignal(signal));
  }

  /**
   * `POST /staff/members`: enrols the holder of `key` with `roles`. A key
   * that is already a current staff key answers its member and changes
   * nothing.
   */
  enrol(
    key: string,
    roles: readonly StaffRole[],
    signal?: AbortSignal,
  ): Answer<"post", "/staff/members"> {
    return this.#client.post("/staff/members", {
      body: { key, roles: [...roles] },
      ...withSignal(signal),
    });
  }

  /** `PUT /staff/members/{staff}/roles`: gives the member exactly `roles`. */
  setRoles(
    staff: string,
    roles: readonly StaffRole[],
    signal?: AbortSignal,
  ): Answer<"put", "/staff/members/{staff}/roles"> {
    return this.#client.put("/staff/members/{staff}/roles", {
      path: { staff },
      body: { roles: [...roles] },
      ...withSignal(signal),
    });
  }

  /** `POST /staff/members/{staff}/keys`: adds a staff key to the member. */
  addKey(
    staff: string,
    key: string,
    signal?: AbortSignal,
  ): Answer<"post", "/staff/members/{staff}/keys"> {
    return this.#client.post("/staff/members/{staff}/keys", {
      path: { staff },
      body: { key },
      ...withSignal(signal),
    });
  }

  /** `DELETE /staff/members/{staff}`: revokes the member with all their keys. */
  revokeMember(staff: string, signal?: AbortSignal): Answer<"delete", "/staff/members/{staff}"> {
    return this.#client.delete("/staff/members/{staff}", {
      path: { staff },
      ...withSignal(signal),
    });
  }

  /** `DELETE /staff/keys/{key_id}`: revokes one staff key. */
  revokeKey(keyId: string, signal?: AbortSignal): Answer<"delete", "/staff/keys/{key_id}"> {
    return this.#client.delete("/staff/keys/{key_id}", {
      path: { key_id: keyId },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases`: a page of the open cases, in the hub's order,
   * after the page whose `next_cursor` is `cursor`, if given.
   */
  cases(cursor?: string, signal?: AbortSignal): Answer<"get", "/moderation/cases"> {
    return this.#client.get("/moderation/cases", {
      ...(cursor !== undefined && { query: { cursor } }),
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/cases/{case_id}`: one case with its reports and its
   * decision. The hub writes each read to the staff log as `case_read`.
   */
  readCase(caseId: string, signal?: AbortSignal): Answer<"get", "/moderation/cases/{case_id}"> {
    return this.#client.get("/moderation/cases/{case_id}", {
      path: { case_id: caseId },
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/cases/{case_id}/decision`: decides an open case and
   * closes it. The same moderator sending the same decision again gets the
   * first one back; any other decision of a closed case gets `case_closed`.
   */
  decide(
    caseId: string,
    decision: components["schemas"]["NewDecision"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/cases/{case_id}/decision"> {
    return this.#client.post("/moderation/cases/{case_id}/decision", {
      path: { case_id: caseId },
      body: decision,
      ...withSignal(signal),
    });
  }

  /**
   * `GET /moderation/complaints`: a page of the open complaints, oldest
   * first, after the page whose `next_cursor` is `cursor`, if given. It
   * holds no text, and the hub logs nothing.
   */
  complaints(cursor?: string, signal?: AbortSignal): Answer<"get", "/moderation/complaints"> {
    return this.#client.get("/moderation/complaints", {
      ...(cursor !== undefined && { query: { cursor } }),
      ...withSignal(signal),
    });
  }

  /**
   * `POST /moderation/complaints/{complaint_id}/decision`: decides a
   * complaint once. The same moderator sending the same decision again gets
   * the first one back; any other decision of it gets `complaint_decided`.
   */
  decideComplaint(
    complaintId: string,
    decision: components["schemas"]["NewComplaintDecision"],
    signal?: AbortSignal,
  ): Answer<"post", "/moderation/complaints/{complaint_id}/decision"> {
    return this.#client.post("/moderation/complaints/{complaint_id}/decision", {
      path: { complaint_id: complaintId },
      body: decision,
      ...withSignal(signal),
    });
  }

  /**
   * `GET /staff/log`: up to 100 entries, newest first, before the seq
   * `before` if given, and the head hash.
   */
  log(before?: number, signal?: AbortSignal): Answer<"get", "/staff/log"> {
    return this.#client.get("/staff/log", {
      ...(before !== undefined && { query: { before } }),
      ...withSignal(signal),
    });
  }
}

/**
 * The routes of the operations service (`bins/ws-ops`, `api/ops.openapi.json`),
 * each signed by `signer` as a staff request for the hub's audience, which
 * is what the service verifies. Made from the service's base URL.
 */
export class StaffOpsClient {
  readonly #client: OpsClient;

  constructor(config: StaffClientConfig) {
    this.#client = createOpsClient(clientConfig(config));
  }

  /**
   * `GET /ops/servers`: the project's servers, for a member with
   * `operate_infrastructure`, as the provider answered at most 60 seconds ago.
   */
  servers(signal?: AbortSignal): Promise<ApiResult<Operation<"/ops/servers", "get", opsPaths>>> {
    return this.#client.get("/ops/servers", withSignal(signal));
  }

  /**
   * `POST /ops/servers/{id}/reboot`: asks the provider to reboot the server
   * `id` of the list gracefully. Within five minutes of an accepted reboot
   * the service answers every request for that server with the same action.
   */
  reboot(
    id: number,
    signal?: AbortSignal,
  ): Promise<ApiResult<Operation<"/ops/servers/{id}/reboot", "post", opsPaths>>> {
    return this.#client.post("/ops/servers/{id}/reboot", {
      path: { id: String(id) },
      ...withSignal(signal),
    });
  }

  /**
   * `GET /ops/servers/{id}/reboot/{action_id}`: how the reboot `actionId`,
   * as `reboot` answered it, of the server `id` stands. The service keeps
   * each server's last read for 60 seconds and answers it again in that time.
   */
  readReboot(
    id: number,
    actionId: number,
    signal?: AbortSignal,
  ): Promise<ApiResult<Operation<"/ops/servers/{id}/reboot/{action_id}", "get", opsPaths>>> {
    return this.#client.get("/ops/servers/{id}/reboot/{action_id}", {
      path: { id: String(id), action_id: String(actionId) },
      ...withSignal(signal),
    });
  }
}
