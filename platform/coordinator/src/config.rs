//! Everything tunable, in one struct. `main.rs` fills it from flags / environment; tests build it directly.

use ibc_game::limits::{LanguageRules, DEFAULT_LANGUAGE};
use ibc_game::GameInfo;

#[derive(Clone, Debug)]
pub struct Config {
    /// Bearer token of the organisers (`/v1/admin/*`, and admin overrides on team endpoints).
    pub admin_token: String,
    /// Shared secret workers present to `POST /v1/workers/register`.
    pub registration_token: String,
    /// A second registration secret: workers registering with it are trusted (they get the `trusted` label,
    /// their results are final and they run spot verifications). `None`: trust is granted by the admin API only.
    pub trusted_registration_token: Option<String>,

    /// Lease length, from grant and from every heartbeat. Protocol v1 says 180 s.
    pub lease_ms: i64,
    /// Upper bound of a `lease` long poll. Protocol v1 says 25 s.
    pub max_wait_ms: u64,
    /// Leases a job may consume before it is dead-lettered. Protocol v1 says 3.
    pub max_attempts: i64,
    /// A queued job is promoted by one priority class for every `aging_ms` it has waited, so lower classes
    /// (bench) cannot starve behind a permanently busy higher class. 0 = strict class order.
    pub aging_ms: i64,
    /// After a `retryable` failure the job is not handed back to the same worker for this long (a worker on
    /// an old patch would otherwise burn all attempts of a job within milliseconds).
    pub retry_grace_ms: i64,
    /// A job is dead-lettered on this many timeouts (`fail` with `code: "timeout"`). Matches are
    /// deterministic, so the default 2 retries a timed-out match once, on another worker, and then gives up.
    pub max_timeouts: i64,
    /// Period of the task that requeues expired leases and closes finished series.
    pub sweep_ms: u64,
    /// Fraction of results from untrusted workers that are re-run by a trusted worker. `tournament` jobs are
    /// always re-run when this is > 0. 0 disables spot verification.
    pub verify_fraction: f64,

    pub max_wasm_bytes: usize,
    /// The game this build plays, under its built-in rules. Its `[[language]]` rows are the languages a
    /// submission may be entered as, `memory_bytes` times a language's row caps the initial memory of an
    /// upload in that language, and its imports are what a bot may import from it when the patch names none
    /// (`wasmcheck::Abi::of`). Matches apply the rows of the job's patch in the runner; the coordinator and
    /// the runner of a patch come from one release (docs/release.md), so the two agree.
    pub game: GameInfo,
    /// Largest accepted blob upload (replays) and request body in general.
    pub max_blob_bytes: usize,
    pub max_map_bytes: usize,
    /// Whether every game is played on a map of the pool (the shooter) or games are played without maps.
    pub scenarios: Scenarios,

    /// Games of unranked series (scrims) a team may request per rolling 24 h.
    pub unranked_daily_games: i64,
    /// Most games in one series an organiser creates, and per pairing of a tournament without maps.
    pub max_series_games: i64,
    /// Most games in one scrim (`POST /v1/scrims`).
    pub max_scrim_games: i64,
    /// Period of the built-in ranked scheduler. 0 = off (use `POST /v1/admin/ranked-batch`).
    pub ranked_interval_ms: u64,
    /// Most series the scheduler creates per round. Below that, `ibc_rating::series_per_batch` sizes each
    /// round to what the live workers can play.
    pub ranked_series_budget: usize,
    /// Between rounds, the scheduler tops the queue up whenever it holds less than this much work for the
    /// live workers (queued jobs x measured seconds per game / live cores), so an idle fleet keeps playing
    /// ranked games. 0 = rounds on `ranked_interval_ms` only.
    pub ranked_backlog_ms: i64,
    /// Only a team with fewer than this many ranked series created in the last `ranked_cap_window_ms`
    /// looks for an opponent.
    pub ranked_cap_series: i64,
    /// A team at its cap may still be drawn as an opponent, up to this many series past it, when every
    /// team near the searching team's rating is at its cap.
    pub ranked_cap_overflow: i64,
    pub ranked_cap_window_ms: i64,
    /// Maps per ranked series, each a full match (sides swap at half-time inside a match, so any count
    /// works; an odd one cannot end level on maps unless a map is drawn).
    pub ranked_games: i64,
    /// `weng-lin` or `elo` (see `rating::by_name`). Changing it on an existing data directory recomputes
    /// every rating from the event ledger at start.
    pub rating_system: String,

    /// A worker counts as live in `/metrics` if it called within this window.
    pub worker_live_ms: i64,
    /// Ladder snapshots kept (older ones are pruned; they can be recomputed from the series table).
    pub ladder_snapshots_kept: i64,
    /// Accounts, sessions, teams of users (docs/api/auth.md).
    pub auth: crate::accounts::AuthConfig,
    /// Placement: a team whose live submission has finished fewer ranked series than this is placing. The
    /// placement task gives it one ranked series at a time, as soon as the last one ends, instead of
    /// waiting for a scheduler round; the ladder shows its rating with no tier. 0 = no placement.
    pub placement_series: i64,
    /// Most placement series started for one team per rolling 24 h, whatever it uploads. Past it, a
    /// placing team waits for the scheduler's rounds like everyone else.
    pub placement_daily_series: i64,
    /// Lowest displayed rating of each tier above Iron, in `TIERS` order (Bronze .. Radiant), ascending.
    /// Display only: the matchmaker never looks at tiers.
    pub tier_floors: [f64; 8],
    /// How long a tournament lock pauses ranked matchmaking (unless the organisers resume it sooner).
    pub tournament_pause_ms: i64,
    /// Rate limits, submission retention and moderation flags (`docs/MODERATION.md`).
    pub moderation: crate::ratelimit::ModerationCfg,

    /// A live submission that stops validating at a patch switch keeps playing this long; then its team is
    /// left out of ranked pairing until it makes a valid submission live.
    pub invalid_grace_ms: i64,
    /// After a patch switch, jobs of the old patch still queued this long are dead-lettered (tournament
    /// jobs excepted): workers that kept the old runner have this long to finish the series that started.
    pub patch_drain_ms: i64,
    /// A balance patch widens every rating's uncertainty by this factor (`on_balance_patch`).
    pub balance_sigma_factor: f64,

    /// The web platform's built files (`web/dist`), served at `/`. `None`: no pages, the API only.
    pub web_dir: Option<std::path::PathBuf>,
    /// The replay viewer's built files (`viewer/dist`), served at `/viewer/`.
    pub viewer_dir: Option<std::path::PathBuf>,
    /// `distribution.json` served at `GET /v1/distribution` (written by `cargo xtask dist`). `None`: 404.
    pub distribution_file: Option<std::path::PathBuf>,
}

/// The `scenarios` setting (`--scenarios`, `IBC_SCENARIOS`): what a game is played on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Scenarios {
    /// Every game is played on a map: series take theirs from the pool (409 `no_maps` while it is empty)
    /// and a stand-alone job names one.
    Required,
    /// Games are played without maps: series are planned without the pool, their games and jobs carry no
    /// map, and a scrim that names maps is refused. Tournaments name a number of games instead of maps.
    None,
}

/// Ladder tiers, lowest first. Iron is everything below `tier_floors[0]`.
pub const TIERS: [&str; 9] = [
    "Iron",
    "Bronze",
    "Silver",
    "Gold",
    "Platinum",
    "Diamond",
    "Ascendant",
    "Immortal",
    "Radiant",
];

/// Default tier floors on the 1500-centred display scale, where both systems put a new team and an
/// average one: Platinum, the middle tier, spans 1450..1550. 100 points is about 64 % expected score
/// between settled teams.
pub const DEFAULT_TIER_FLOORS: [f64; 8] = [
    1150.0, 1250.0, 1350.0, 1450.0, 1550.0, 1650.0, 1750.0, 1850.0,
];

impl Config {
    /// The defaults, for a ladder of `game`.
    pub fn new(game: GameInfo) -> Config {
        Config {
            admin_token: String::new(),
            registration_token: String::new(),
            trusted_registration_token: None,
            lease_ms: 180_000,
            max_wait_ms: 25_000,
            max_attempts: 3,
            aging_ms: 600_000,
            retry_grace_ms: 30_000,
            max_timeouts: 2,
            sweep_ms: 2_000,
            verify_fraction: 0.05,
            max_wasm_bytes: 16 << 20,
            game,
            max_blob_bytes: 64 << 20,
            max_map_bytes: 1 << 20,
            scenarios: Scenarios::Required,
            unranked_daily_games: 100,
            max_series_games: 20,
            max_scrim_games: 5,
            ranked_interval_ms: 600_000,
            ranked_series_budget: 16,
            ranked_backlog_ms: 120_000,
            ranked_cap_series: 5,
            ranked_cap_overflow: 5,
            ranked_cap_window_ms: 900_000,
            ranked_games: 3,
            rating_system: "weng-lin".to_string(),
            worker_live_ms: 90_000,
            ladder_snapshots_kept: 200,
            auth: crate::accounts::AuthConfig::default(),
            placement_series: 3,
            placement_daily_series: 9,
            tier_floors: DEFAULT_TIER_FLOORS,
            tournament_pause_ms: 3_600_000,
            moderation: Default::default(),
            invalid_grace_ms: 86_400_000,
            patch_drain_ms: 3_600_000,
            balance_sigma_factor: 1.5,
            web_dir: None,
            viewer_dir: None,
            distribution_file: None,
        }
    }

    /// The tier of a displayed rating.
    pub fn tier(&self, display: f64) -> &'static str {
        TIERS[self
            .tier_floors
            .iter()
            .filter(|&&floor| display >= floor)
            .count()]
    }

    /// The matchmaker's policy: `ibc_rating`'s defaults with this ladder's series cap.
    pub fn matchmaking(&self) -> ibc_rating::MatchmakingConfig {
        let clamp = |n: i64| u32::try_from(n.max(0)).unwrap_or(u32::MAX);
        ibc_rating::MatchmakingConfig {
            series_cap: clamp(self.ranked_cap_series),
            cap_overflow: clamp(self.ranked_cap_overflow),
            ..ibc_rating::MatchmakingConfig::default()
        }
    }

    /// The languages a submission may be entered as: the game's rows but `default`.
    pub fn languages(&self) -> Vec<&str> {
        self.game
            .limits
            .languages
            .iter()
            .map(|r| r.name.as_str())
            .filter(|&n| n != DEFAULT_LANGUAGE)
            .collect()
    }

    /// The allowances of a submission entered as `language`, if the game has a row for it.
    pub fn allowance(&self, language: &str) -> Option<LanguageRules> {
        self.languages()
            .contains(&language)
            .then(|| self.game.limits.language(language))
    }

    /// Largest initial memory of an upload in `language`: what the runner caps a unit of it at.
    pub fn memory_cap(&self, language: &str) -> u64 {
        let limits = &self.game.limits;
        limits.language(language).memory_cap(limits.memory_bytes)
    }
}
