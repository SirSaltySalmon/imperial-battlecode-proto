//! Tournaments where games are played without maps (`scenarios = none`): games per pairing is a number of
//! its own and every game is queued without a map. Also `GET /v1/config`, which tells the pages which kind
//! of ladder this is.

mod common;

use axum::http::StatusCode;
use common::{bot_wasm, Harness, MockWorker, ADMIN};
use ibc_coordinator::config::Scenarios;
use ibc_coordinator::util::sha256_hex;
use serde_json::{json, Value};

fn without_maps() -> Harness {
    Harness::new(|c| c.scenarios = Scenarios::None)
}

async fn act(h: &Harness, id: &str, action: &str) -> Value {
    h.admin(
        "POST",
        &format!("/v1/admin/tournaments/{id}/{action}"),
        Value::Null,
    )
    .await
}

async fn public_view(h: &Harness, id: &str) -> Value {
    h.ok("GET", &format!("/v1/tournaments/{id}"), None, Value::Null)
        .await
}

fn pairings(view: &Value) -> Vec<Value> {
    view["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["pairings"].as_array().unwrap().clone())
        .collect()
}

/// Lease and complete every queued job, closing series as they finish, until nothing is left. No job may
/// name a map. Returns how many were played.
async fn play_out(h: &Harness, w: &MockWorker) -> usize {
    let mut played = 0;
    loop {
        let jobs = w.lease(h, 16, 0).await;
        if jobs.is_empty() {
            return played;
        }
        for job in &jobs {
            assert!(job.get("map").is_none(), "{job}");
            let (status, out) = w.complete(h, job).await;
            assert_eq!(status, StatusCode::OK, "{out}");
        }
        played += jobs.len();
        h.app.sweep().unwrap();
    }
}

const TEAMS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

/// A single elimination bracket of `TEAMS`, three games per pairing, drafted without maps, locked, started
/// and played out (not revealed). Returns its id and public view.
async fn played_bracket(h: &Harness) -> (String, Value) {
    h.league(&TEAMS).await;
    let created = h
        .admin(
            "POST",
            "/v1/admin/tournaments",
            json!({"name": "weekly", "format": "single", "games": 3}),
        )
        .await;
    assert_eq!(
        (&created["games"], &created["map_count"], &created["maps"]),
        (&json!(3), &json!(0), &json!([]))
    );
    let id = created["id"].as_str().unwrap().to_string();
    act(h, &id, "lock").await;
    let shas: String = h
        .app
        .db
        .tx(|tx| {
            Ok(tx.query_row(
                "SELECT map_shas FROM tournaments WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(shas, "[]");
    act(h, &id, "start").await;
    let w = MockWorker::register(h, "w", false).await;
    // Four entrants: three pairings of three games.
    assert_eq!(play_out(h, &w).await, 9);
    let view = public_view(h, &id).await;
    assert_eq!(view["status"], "finished", "{view}");
    (id, view)
}

#[tokio::test]
async fn a_bracket_is_played_to_a_champion_without_maps() {
    let h = without_maps();
    let (_, view) = played_bracket(&h).await;
    assert_eq!(view["games"], 3);
    // The mock gives every game to the bot with the smaller hash, so that team wins every pairing 3-0.
    let played: Vec<Value> = pairings(&view)
        .into_iter()
        .filter(|p| p["state"] == "done")
        .collect();
    assert_eq!(played.len(), 3);
    for p in &played {
        assert_eq!(p["decided_by"], "games");
        let won = p["games_won"].as_array().unwrap();
        assert_eq!(won[0].as_f64().unwrap() + won[1].as_f64().unwrap(), 3.0);
    }
    let best = TEAMS
        .iter()
        .min_by_key(|n| sha256_hex(&bot_wasm(n)))
        .unwrap();
    let champion = view["entrants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == *best)
        .unwrap()["team_id"]
        .clone();
    assert_eq!(view["winner"], champion);
    let list = h.ok("GET", "/v1/tournaments", None, Value::Null).await;
    assert_eq!(list["tournaments"][0]["games"], 3);
}

#[tokio::test]
async fn games_without_maps_stay_hidden_until_the_reveal() {
    let h = without_maps();
    let (id, view) = played_bracket(&h).await;
    assert!(view["maps"].is_null(), "{view}");
    let matches = h.ok("GET", "/v1/matches", None, Value::Null).await;
    assert_eq!(matches["matches"], json!([]));
    let revealed = act(&h, &id, "reveal").await;
    assert_eq!(
        (&revealed["maps"], &revealed["maps_revealed"]),
        (&json!([]), &json!(true))
    );
    let view = public_view(&h, &id).await;
    assert_eq!(
        (&view["maps"], &view["map_count"], &view["games"]),
        (&json!([]), &json!(0), &json!(3))
    );
    // There are no maps to add to the pool: it keeps the one `league` uploaded.
    let pool = h.ok("GET", "/v1/maps", None, Value::Null).await;
    assert_eq!(pool["maps"].as_array().unwrap().len(), 1, "{pool}");
    let matches = h
        .ok("GET", "/v1/matches?kind=tournament", None, Value::Null)
        .await;
    let matches = matches["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 9);
    assert!(
        matches
            .iter()
            .all(|m| m["map"].is_null() && m["state"] == "done"),
        "{matches:?}"
    );
    let series = pairings(&view)[0]["series_id"]
        .as_str()
        .unwrap()
        .to_string();
    let series = h
        .ok("GET", &format!("/v1/series/{series}"), None, Value::Null)
        .await;
    assert_eq!(series["games"], 3);
    let games = series["matches"].as_array().unwrap();
    assert!(games.iter().all(|g| g["map"].is_null()), "{series}");
    for pair in games.windows(2) {
        assert_ne!(pair[0]["bot_a"]["name"], pair[1]["bot_a"]["name"]);
    }
}

#[tokio::test]
async fn a_draft_without_maps_names_an_odd_number_of_games_and_no_maps() {
    let h = without_maps();
    h.league(&["alpha", "beta"]).await;
    let h = &h;
    let post = |body: Value| async move {
        h.call("POST", "/v1/admin/tournaments", Some(ADMIN), body)
            .await
    };
    for (body, says) in [
        (json!({"name": "x", "format": "single", "games": 2}), "odd"),
        (json!({"name": "x", "format": "single", "games": 0}), "odd"),
        // Over the most games an organiser's series may have (`max_series_games`, 20).
        (json!({"name": "x", "format": "single", "games": 21}), "odd"),
        (json!({"name": "x", "format": "single"}), "required"),
        (
            json!({"name": "x", "format": "single", "games": 3, "maps": ["arena"]}),
            "without maps",
        ),
    ] {
        let (status, out) = post(body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {out}");
        assert!(
            out["message"].as_str().unwrap().contains(says),
            "{body}: {out}"
        );
    }
    // An empty map list names no map.
    let (status, out) =
        post(json!({"name": "x", "format": "single", "games": 1, "maps": []})).await;
    assert_eq!(status, StatusCode::CREATED, "{out}");
    assert_eq!(out["games"], 1);
}

#[tokio::test]
async fn the_config_says_whether_games_are_played_on_maps() {
    for (scenarios, name) in [(Scenarios::Required, "required"), (Scenarios::None, "none")] {
        let h = Harness::new(|c| c.scenarios = scenarios);
        let config = h.ok("GET", "/v1/config", None, Value::Null).await;
        assert_eq!(config, json!({"scenarios": name}));
    }
}
