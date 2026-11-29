//! `scenarios`: a coordinator whose game has no maps plans, queues and rates series without any.

mod common;

use axum::http::StatusCode;
use common::{Harness, MockWorker, ADMIN};
use ibc_coordinator::config::Scenarios;
use serde_json::{json, Value};

fn without_maps() -> Harness {
    Harness::new(|c| c.scenarios = Scenarios::None)
}

fn map_usage_rows(h: &Harness) -> i64 {
    h.app
        .db
        .tx(|tx| Ok(tx.query_row("SELECT COUNT(*) FROM map_usage", [], |r| r.get(0))?))
        .unwrap()
}

/// Lease every queued job, check that none names a map, and complete them all.
async fn play_all(h: &Harness, w: &MockWorker) -> usize {
    let jobs = w.lease(h, 16, 0).await;
    for job in &jobs {
        assert!(job.get("map").is_none(), "{job}");
        assert_eq!(w.complete(h, job).await.0, StatusCode::OK);
    }
    jobs.len()
}

#[tokio::test]
async fn ranked_series_and_scrims_are_played_and_rated_without_maps() {
    let mut h = without_maps();
    let teams = h.league(&["alpha", "beta"]).await;
    // The pool keeps working (`league` uploaded one map), but series do not consult it.
    assert_eq!(
        h.ok("GET", "/v1/maps", None, Value::Null).await["maps"][0]["name"],
        "arena"
    );

    let batch = h
        .admin(
            "POST",
            "/v1/admin/ranked-batch",
            json!({"pairings": [["alpha", "beta"]], "games": 3}),
        )
        .await;
    let ranked = format!("/v1/series/{}", batch["series"][0].as_str().unwrap());
    let series = h.ok("GET", &ranked, None, Value::Null).await;
    let games = series["matches"].as_array().unwrap();
    assert_eq!(games.len(), 3);
    assert!(games.iter().all(|g| g["map"].is_null()), "{series}");
    for pair in games.windows(2) {
        assert_ne!(pair[0]["bot_a"]["name"], pair[1]["bot_a"]["name"]);
    }

    let alpha = Some(teams[0].1.as_str());
    let (status, scrim) = h
        .call(
            "POST",
            "/v1/scrims",
            alpha,
            json!({"opponent_team_id": "beta", "games": 2}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{scrim}");
    let (status, err) = h
        .call(
            "POST",
            "/v1/scrims",
            alpha,
            json!({"opponent_team_id": "beta", "maps": ["arena"]}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        err["message"].as_str().unwrap().contains("without maps"),
        "{err}"
    );

    let w = MockWorker::register(&h, "w", true).await;
    assert_eq!(play_all(&h, &w).await, 5);
    h.app.sweep().unwrap();
    let series = h.ok("GET", &ranked, None, Value::Null).await;
    assert_eq!(
        (series["state"].as_str(), series["rated"].as_bool()),
        (Some("done"), Some(true))
    );
    let scrim = h
        .ok(
            "GET",
            &format!("/v1/series/{}", scrim["series_id"].as_str().unwrap()),
            None,
            Value::Null,
        )
        .await;
    assert_eq!(
        (scrim["state"].as_str(), scrim["rated"].as_bool()),
        (Some("done"), Some(false))
    );
    let ladder = h.ok("GET", "/v1/ladder", None, Value::Null).await;
    assert!(
        ladder.as_array().unwrap().iter().all(|t| t["games"] == 3),
        "{ladder}"
    );
    let matches = h.ok("GET", "/v1/matches", None, Value::Null).await;
    let matches = matches["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 5);
    assert!(matches
        .iter()
        .all(|m| m["map"].is_null() && m["state"] == "done"));

    // No map hosted a game, and a restart's usage backfill does not count the games without one.
    assert_eq!(map_usage_rows(&h), 0);
    h.reopen(|_| {});
    assert_eq!(map_usage_rows(&h), 0);
}

#[tokio::test]
async fn a_stand_alone_job_needs_a_map_only_where_games_are_played_on_maps() {
    for (scenarios, expected) in [
        (Scenarios::Required, StatusCode::BAD_REQUEST),
        (Scenarios::None, StatusCode::OK),
    ] {
        let h = Harness::new(|c| c.scenarios = scenarios);
        h.set_patch().await;
        let (a, b) = (h.blob(b"bot a").await, h.blob(b"bot b").await);
        let (status, out) = h
            .call(
                "POST",
                "/v1/admin/jobs",
                Some(ADMIN),
                json!({"bot_a": {"sha256": a}, "bot_b": {"sha256": b}, "seed": 1}),
            )
            .await;
        assert_eq!(status, expected, "{scenarios:?}: {out}");
        if status == StatusCode::OK {
            let w = MockWorker::register(&h, "w", true).await;
            assert_eq!(play_all(&h, &w).await, 1);
            let job = h
                .admin(
                    "GET",
                    &format!("/v1/admin/jobs/{}", out["job_id"].as_str().unwrap()),
                    Value::Null,
                )
                .await;
            assert_eq!(job["state"], "done");
            assert!(job["spec"].get("map").is_none(), "{job}");
        }
    }
}
