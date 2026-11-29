import { describe, expect, it } from "vitest";
import { ApiError, type Match, type Pairing } from "../src/api";
import {
  cellText,
  checkTournamentGames,
  checkTournamentMaps,
  decidedText,
  errorText,
  formatBytes,
  formatDuration,
  groupSeries,
  isFlagged,
  objectColumns,
  pairingSide,
  resultFor,
  safeUrl,
  scoreText,
  seriesResultFor,
  seriesScoreText,
  splitList,
  tierLabel,
  tournamentFacts,
  viewerHref,
  replayPath,
} from "../src/format";

const match = (over: Partial<Match> = {}): Match => ({
  match_id: "m1",
  series_id: "s1",
  index: 0,
  kind: "ranked",
  map: "crossfire",
  seed: 1,
  bot_a: { team_id: "a", name: "Alpha" },
  bot_b: { team_id: "b", name: "Beta" },
  state: "done",
  winner: 0,
  winner_team: "a",
  outcome: "a",
  score: [7, 4],
  ticks: 900,
  replay_url: "/v1/matches/m1/replay",
  verified: false,
  created_at: "2026-11-25T10:00:00Z",
  finished_at: "2026-11-25T10:01:00Z",
  ...over,
});

const pairing = (over: Partial<Pairing> = {}): Pairing => ({
  a: "t1",
  b: "t2",
  seed_a: 1,
  seed_b: 8,
  games_won: [1, 1],
  score: [20, 20],
  winner: "t1",
  decided_by: "seed",
  ...over,
});

describe("errors as text", () => {
  it("says not available yet for missing endpoints", () => {
    expect(errorText(new ApiError(404, "", "HTTP 404", null))).toMatch(/not available yet/i);
  });
  it("gives the retry time of a 429", () => {
    expect(errorText(new ApiError(429, "rate_limited", "Too many uploads.", 125))).toBe(
      "Too many uploads. Try again in 3 min.",
    );
    expect(errorText(new ApiError(429, "rate_limited", "slow down", null))).toBe("slow down. Try again later.");
  });
  it("passes other messages through", () => {
    expect(errorText(new ApiError(400, "bad_request", "games must be between 1 and 5", null))).toBe(
      "games must be between 1 and 5",
    );
    expect(errorText(new Error("boom"))).toBe("boom");
  });
});

describe("labels", () => {
  it("shows Provisional before a tier", () => {
    expect(tierLabel({ tier: "Gold", provisional: true })).toBe("Provisional");
    expect(tierLabel({ tier: "Radiant", provisional: false })).toBe("Radiant");
    expect(tierLabel({ tier: null, provisional: false })).toBe("—");
  });
  it("formats durations and sizes", () => {
    expect(formatDuration(45)).toBe("45 s");
    expect(formatDuration(60)).toBe("1 min");
    expect(formatDuration(3600 + 300)).toBe("1 h 5 min");
    expect(formatBytes(2048)).toBe("2.0 KiB");
  });
});

describe("matches", () => {
  it("links the embedded viewer to the same-origin replay", () => {
    expect(viewerHref("m 1")).toBe("/viewer/?replay=/v1/matches/m%201/replay");
  });
  it("asks for the team view of a match the signed-in team played", () => {
    expect(replayPath("m1", "team")).toBe("/v1/matches/m1/replay?view=team");
    const href = viewerHref("m1", "team");
    expect(new URL(href, "http://x").searchParams.get("replay")).toBe("/v1/matches/m1/replay?view=team");
  });
  it("scores and results", () => {
    expect(scoreText(match())).toBe("7–4");
    expect(scoreText(match({ state: "queued", score: null }))).toBe("queued");
    expect(resultFor(match(), "a")).toBe("won");
    expect(resultFor(match(), "b")).toBe("lost");
    expect(resultFor(match({ outcome: "draw" }), "b")).toBe("draw");
    expect(resultFor(match(), "c")).toBe("");
  });
});

describe("series", () => {
  const swapped = { bot_a: { team_id: "b", name: "Beta" }, bot_b: { team_id: "a", name: "Alpha" } };
  const games = [
    match({ match_id: "m3", series_id: "s1", index: 2, outcome: "a", finished_at: "2026-11-25T10:03:00Z" }),
    match({ match_id: "x1", series_id: "s2", index: 0, state: "running", outcome: null, score: null, finished_at: null }),
    match({ match_id: "m2", series_id: "s1", index: 1, ...swapped, outcome: "a", finished_at: "2026-11-25T10:02:00Z" }),
    match({ match_id: "m1", series_id: "s1", index: 0, outcome: "a" }),
  ];

  it("groups games by series in first-seen order and scores across side swaps", () => {
    const [s1, s2] = groupSeries(games);
    expect(s1!.matches.map((m) => m.index)).toEqual([0, 1, 2]);
    expect([s1!.team_a.team_id, s1!.wins_a, s1!.wins_b]).toEqual(["a", 2, 1]);
    expect(s1!.when).toBe("2026-11-25T10:03:00Z");
    expect(seriesScoreText(s1!)).toBe("2–1");
    expect(seriesResultFor(s1!, "a")).toBe("won");
    expect(seriesResultFor(s1!, "b")).toBe("lost");
    expect(seriesResultFor(s1!, "c")).toBe("");
    expect(s2!.state).toBe("running");
    expect(seriesScoreText(s2!)).toBe("0–0 (running)");
    expect(seriesResultFor(s2!, "a")).toBe("");
  });
  it("counts draws", () => {
    const [s] = groupSeries([match({ outcome: "draw" }), match({ index: 1, outcome: "b" })]);
    expect(seriesScoreText(s!)).toBe("0–1, 1 draw");
  });
});

describe("brackets", () => {
  it("flags seed decisions and says how a pairing was decided", () => {
    expect(isFlagged(pairing())).toBe(true);
    expect(isFlagged(pairing({ decided_by: "games" }))).toBe(false);
    expect(decidedText(pairing({ decided_by: "games", games_won: [2, 1] }))).toBe("games 2–1");
    expect(decidedText(pairing({ decided_by: "score", score: [25, 24] }))).toBe("score 25–24");
    expect(decidedText(pairing())).toBe("higher seed (level on games and score)");
    expect(decidedText(pairing({ decided_by: null }))).toBe("");
  });
  it("names sides", () => {
    expect(pairingSide(pairing({ a_name: "Alpha" }), "a")).toBe("Alpha");
    expect(pairingSide(pairing(), "b")).toBe("t2");
    expect(pairingSide(pairing({ b: null }), "b")).toBe("bye");
    expect(pairingSide(pairing({ b: null, state: "bye" }), "b")).toBe("bye");
    expect(pairingSide(pairing({ b: null, state: "waiting" }), "b")).toBe("to be decided");
  });
  it("wants an odd map count", () => {
    expect(checkTournamentMaps([])).not.toBeNull();
    expect(checkTournamentMaps(["a", "b"])).toMatch(/odd/);
    expect(checkTournamentMaps(["a", "b", "c"])).toBeNull();
    expect(splitList("a, b ,, c")).toEqual(["a", "b", "c"]);
  });
  it("wants an odd, whole number of games where there are no maps", () => {
    expect(checkTournamentGames(3)).toBeNull();
    expect(checkTournamentGames(1)).toBeNull();
    expect(checkTournamentGames(4)).toMatch(/odd/);
    expect(checkTournamentGames(0)).not.toBeNull();
    expect(checkTournamentGames(2.5)).not.toBeNull();
    expect(checkTournamentGames(Number(""))).not.toBeNull();
  });
  it("describes a tournament, with a maps part only when there are maps to show", () => {
    const t = { format: "single" as const, status: "running", games: 3, maps: ["a", "b", "c"] };
    expect(tournamentFacts(t)).toBe("single elimination · running · 3 games per pairing · maps: a, b, c");
    expect(tournamentFacts({ ...t, maps: [] })).toBe("single elimination · running · 3 games per pairing");
    expect(tournamentFacts({ ...t, maps: null, games: 1 })).toBe("single elimination · running · 1 game per pairing");
    expect(tournamentFacts({ format: "double", status: "draft", maps: null })).toBe("double elimination · draft");
  });
});

describe("generic tables", () => {
  it("collects columns and renders cells", () => {
    expect(objectColumns([{ a: 1 }, { b: 2, a: 3 }])).toEqual(["a", "b"]);
    expect(cellText(null)).toBe("—");
    expect(cellText({ x: 1 })).toBe('{"x":1}');
  });
  it("only links safe URLs", () => {
    expect(safeUrl("/dl/ibc.tar.gz")).toBe("/dl/ibc.tar.gz");
    expect(safeUrl("https://example.org/x")).toBe("https://example.org/x");
    expect(safeUrl("javascript:alert(1)")).toBeNull();
    expect(safeUrl("//evil.example/x")).toBeNull();
  });
});
