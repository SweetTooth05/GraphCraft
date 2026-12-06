//! End-to-end checks over the same router the HTTP server uses. These do not
//! bind a port; they exercise the API contract directly against a seeded
//! temporary workspace.

use graphcraft_studio::http::{Reply, Request};
use graphcraft_studio::{Studio, router};
use std::collections::BTreeMap;

fn request(method: &str, path: &str, body: serde_json::Value) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: BTreeMap::new(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        body: serde_json::to_vec(&body).unwrap(),
    }
}

fn json(reply: Reply) -> serde_json::Value {
    serde_json::from_slice(&reply.body).unwrap_or_else(|e| {
        panic!(
            "reply was not JSON: {e} ({})",
            String::from_utf8_lossy(&reply.body)
        )
    })
}

#[test]
fn api_seeds_and_serves_the_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let studio = Studio::open(dir.path()).unwrap();

    let health = json(
        router::dispatch(
            &studio,
            &request("GET", "/api/health", serde_json::json!({})),
        )
        .unwrap(),
    );
    assert_eq!(health["ok"], true);

    let state = json(
        router::dispatch(
            &studio,
            &request("GET", "/api/state", serde_json::json!({})),
        )
        .unwrap(),
    );
    assert_eq!(state["version"], env!("CARGO_PKG_VERSION"));
    assert!(state["lake"]["databases"].as_array().unwrap().len() >= 1);
    assert!(!state["pipelines"].as_array().unwrap().is_empty());

    let query = json(router::dispatch(
        &studio,
        &request(
            "POST",
            "/api/lake/query",
            serde_json::json!({
                "sql": "SELECT order_date, SUM(total_sales) AS revenue FROM sales.sales GROUP BY order_date ORDER BY order_date DESC LIMIT 4"
            }),
        ),
    )
    .unwrap());
    assert_eq!(query["rows"].as_array().unwrap().len(), 4);
    assert!(query["rows"][0][1].as_f64().unwrap() > 0.0);

    let svg = router::dispatch(
        &studio,
        &request("GET", "/api/report/svg", serde_json::json!({})),
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&svg.body).starts_with("<svg"));
}

#[test]
fn stream_push_is_committed_and_pipeline_runs() {
    let dir = tempfile::tempdir().unwrap();
    let studio = Studio::open(dir.path()).unwrap();

    let pushed = json(router::dispatch(
        &studio,
        &request(
            "POST",
            "/api/streams/live_orders/events",
            serde_json::json!({ "events": [
                { "event_id": "e1", "ts": "2026-12-06T10:00:00Z", "region": "Europe", "product": "Contoso", "units": 2, "revenue": 19.5 },
                { "event_id": "e2", "ts": "2026-12-06T10:00:01Z", "region": "Asia", "product": "Contoso", "units": 1, "revenue": 7.0 }
            ]}),
        ),
    )
    .unwrap());
    assert_eq!(pushed["accepted"], 2);

    let mut committed = 0;
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let data = studio.lake.read_limit("sales", "live_orders", 10).unwrap();
        committed = data.rows.len();
        if committed >= 2 {
            break;
        }
    }
    assert!(committed >= 2, "stream did not commit to Delta");

    let listed = json(
        router::dispatch(
            &studio,
            &request("GET", "/api/pipelines", serde_json::json!({})),
        )
        .unwrap(),
    );
    let id = listed.as_array().unwrap()[0]["id"].as_str().unwrap();
    let run = json(
        router::dispatch(
            &studio,
            &request(
                "POST",
                &format!("/api/pipelines/{id}/run"),
                serde_json::json!({}),
            ),
        )
        .unwrap(),
    );
    assert_eq!(run["status"], "ok");
    assert!(
        run["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["rows_out"].as_u64().unwrap() > 0)
    );
}

#[test]
fn node_edits_touch_one_node_only() {
    let dir = tempfile::tempdir().unwrap();
    let studio = Studio::open(dir.path()).unwrap();
    let listed = json(
        router::dispatch(
            &studio,
            &request("GET", "/api/pipelines", serde_json::json!({})),
        )
        .unwrap(),
    );
    let id = listed.as_array().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let before = json(
        router::dispatch(
            &studio,
            &request(
                "GET",
                &format!("/api/pipelines/{id}"),
                serde_json::json!({}),
            ),
        )
        .unwrap(),
    );
    let node_id = before["nodes"][1]["id"].as_str().unwrap().to_string();
    let updated = json(router::dispatch(
        &studio,
        &request(
            "PATCH",
            &format!("/api/pipelines/{id}/nodes/{node_id}"),
            serde_json::json!({ "name": "Edited step", "config": { "name": "day", "expr": "order_date" } }),
        ),
    )
    .unwrap());
    assert_eq!(updated["nodes"][1]["name"], "Edited step");
    assert_eq!(updated["nodes"][0], before["nodes"][0]);
    assert_eq!(
        updated["nodes"].as_array().unwrap().len(),
        before["nodes"].as_array().unwrap().len()
    );
}
