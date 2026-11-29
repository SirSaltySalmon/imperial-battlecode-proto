import { describe, expect, it } from "vitest";
import { Api, ApiError, buildUrl, parseRetryAfter, toApiError } from "../src/api";
import { loadSession } from "../src/session";

interface Call {
  url: string;
  init: RequestInit;
}

/** A fetch that records calls and answers from a table of `METHOD path` -> [status, body, headers]. */
function fakeFetch(answers: Record<string, [number, unknown, Record<string, string>?]>) {
  const calls: Call[] = [];
  const f = async (input: RequestInfo | URL, init: RequestInit = {}) => {
    const url = String(input);
    calls.push({ url, init });
    const key = `${init.method ?? "GET"} ${url.split("?")[0]}`;
    const [status, body, headers] = answers[key] ?? [404, ""];
    const text = typeof body === "string" ? body : JSON.stringify(body);
    return new Response(text, { status, headers });
  };
  return { fetch: f as typeof fetch, calls };
}

describe("errors", () => {
  it("reads the API's error body", () => {
    const e = toApiError(409, null, '{"error":"conflict","message":"name taken"}');
    expect(e.status).toBe(409);
    expect(e.code).toBe("conflict");
    expect(e.message).toBe("name taken");
  });

  it("keeps the status line when the body is not the API's", () => {
    const e = toApiError(404, null, "");
    expect([e.status, e.code, e.message]).toEqual([404, "", "HTTP 404"]);
  });

  it("takes the retry time from the header, else the body, for 429 only", () => {
    expect(toApiError(429, "30", '{"error":"rate_limited","message":"slow down"}').retryAfter).toBe(30);
    expect(toApiError(429, null, '{"error":"rate_limited","message":"x","retry_after":12.2}').retryAfter).toBe(13);
    expect(toApiError(400, "30", "").retryAfter).toBeNull();
  });

  it("parses Retry-After as seconds or a date", () => {
    expect(parseRetryAfter("5")).toBe(5);
    expect(parseRetryAfter(null)).toBeNull();
    const now = Date.parse("2026-01-01T00:00:00Z");
    expect(parseRetryAfter("Thu, 01 Jan 2026 00:01:00 GMT", now)).toBe(60);
    expect(parseRetryAfter("nonsense")).toBeNull();
  });
});

describe("client", () => {
  it("builds URLs without empty query values", () => {
    expect(buildUrl("/v1", "matches", { team: "t1", kind: undefined, limit: 20, before: "" })).toBe(
      "/v1/matches?team=t1&limit=20",
    );
    expect(buildUrl("/v1", "/me")).toBe("/v1/me");
  });

  it("sends the CSRF header on writes only, with same-origin credentials", async () => {
    const { fetch, calls } = fakeFetch({
      "GET /v1/me": [200, { user: null, team: null }],
      "POST /v1/teams": [201, { team: { id: "t1", name: "x" }, join_code: "J" }],
    });
    const api = new Api({ fetch });
    await api.me();
    await api.createTeam("x");
    const get = calls[0]!.init.headers as Record<string, string>;
    const post = calls[1]!.init.headers as Record<string, string>;
    expect(get["X-IBC-CSRF"]).toBeUndefined();
    expect(post["X-IBC-CSRF"]).toBe("1");
    expect(post["Content-Type"]).toBe("application/json");
    expect(calls[1]!.init.body).toBe('{"name":"x"}');
    expect(calls.every((c) => c.init.credentials === "same-origin")).toBe(true);
  });

  it("uploads the raw module with language, live and note in the query", async () => {
    const { fetch, calls } = fakeFetch({ "POST /v1/submissions": [201, { submission_id: "s1", live: true }] });
    const api = new Api({ fetch, token: () => "ibt123" });
    const wasm = new Blob([new Uint8Array([0, 97, 115, 109])]);
    await api.upload(wasm, "cpp", false, "  faster  ");
    expect(calls[0]!.url).toBe("/v1/submissions?language=cpp&live=false&note=faster");
    const headers = calls[0]!.init.headers as Record<string, string>;
    expect(headers["Content-Type"]).toBe("application/wasm");
    expect(headers.Authorization).toBe("Bearer ibt123");
    expect(calls[0]!.init.body).toBe(wasm);
  });

  it("reads whether games are played on maps", async () => {
    const none = fakeFetch({ "GET /v1/config": [200, { scenarios: "none" }] });
    expect(await new Api({ fetch: none.fetch }).config()).toEqual({ scenarios: "none" });
    const broken = fakeFetch({ "GET /v1/config": [500, { error: "internal", message: "db down" }] });
    await expect(new Api({ fetch: broken.fetch }).config()).rejects.toBeInstanceOf(ApiError);
  });

  it("reads list endpoints from their key", async () => {
    const { fetch } = fakeFetch({
      "GET /v1/maps": [200, { maps: [{ name: "crossfire", sha256: "ab", in_pool: true }] }],
      "GET /v1/admin/audit": [200, { entries: [{ seq: 1 }] }],
    });
    const api = new Api({ fetch });
    expect((await api.maps()).map((m) => m.name)).toEqual(["crossfire"]);
    expect(await api.adminAudit()).toEqual([{ seq: 1 }]);
  });

  it("throws ApiError with the server's message", async () => {
    const { fetch } = fakeFetch({
      "POST /v1/scrims": [429, { error: "quota_exceeded", message: "100 of 100 used" }, { "Retry-After": "600" }],
    });
    const err = await new Api({ fetch }).scrim({ opponent_team_id: "t2", games: 1 }).catch((e) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err.status).toBe(429);
    expect(err.message).toBe("100 of 100 used");
    expect(err.retryAfter).toBe(600);
  });
});

describe("session", () => {
  it("uses GET me for a session", async () => {
    const { fetch } = fakeFetch({
      "GET /v1/me": [200, { user: { id: "u", email: "a@b", display_name: "A", is_admin: true }, team: null }],
    });
    const s = await loadSession(new Api({ fetch }));
    expect(s).toMatchObject({ via: "session", isAdmin: true, team: null });
  });

  it("is signed out when me says 401 and there is no token", async () => {
    const { fetch } = fakeFetch({ "GET /v1/me": [401, { error: "unauthorized", message: "no" }] });
    expect((await loadSession(new Api({ fetch }))).via).toBe("none");
  });

  it("falls back to GET team for a team or organiser token", async () => {
    const noUser: [number, unknown] = [403, { error: "user_required", message: "this endpoint needs a user" }];
    const team = fakeFetch({
      "GET /v1/me": noUser,
      "GET /v1/team": [200, { team_id: "t1", name: "Alpha", live_submission: null }],
    });
    expect(await loadSession(new Api({ fetch: team.fetch, token: () => "ibt" }))).toMatchObject({
      via: "token",
      team: { id: "t1", name: "Alpha" },
    });
    const admin = fakeFetch({ "GET /v1/me": noUser, "GET /v1/team": [200, { admin: true }] });
    expect(await loadSession(new Api({ fetch: admin.fetch, token: () => "adm" }))).toMatchObject({
      via: "token",
      isAdmin: true,
    });
  });
});
