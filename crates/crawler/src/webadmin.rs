use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::get,
};
use log::*;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::Arc,
};
use tokio::net::TcpListener;

type Allowlist = Arc<Option<crate::allowlist::Buffer>>;
type Trackers = Arc<crate::tracker::Buffer>;
type Scrapers = Arc<crate::scraper::Buffer>;

#[derive(Clone)]
struct AppState {
    allowlist: Allowlist,
    scrapers: Scrapers,
    trackers: Trackers,
    info_hash_capacity: usize,
}

#[derive(Deserialize)]
struct HostQuery {
    rule: String,
}

pub async fn serve(
    socket: SocketAddr,
    allowlist: Allowlist,
    scrapers: Scrapers,
    trackers: Trackers,
    info_hash_capacity: usize,
) {
    let listener = TcpListener::bind(socket).await.unwrap();
    info!(
        "listen web-api on http://{}",
        listener.local_addr().unwrap()
    );
    axum::serve(
        listener,
        Router::new()
            .route("/", get(|| async { "Welcome to btracker-crawler API!" })) // @TODO
            .route("/api/allow", get(api_allow))
            .route("/api/allowlist", get(api_allowlist))
            .route("/api/disallow", get(api_disallow))
            .route("/api/review", get(api_review))
            .with_state(AppState {
                allowlist,
                info_hash_capacity,
                scrapers,
                trackers,
            })
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .unwrap();
}

async fn api_review(
    state: State<AppState>,
) -> Result<Json<HashMap<SocketAddr, HashSet<String>>>, (StatusCode, String)> {
    let allowlist = match state.allowlist.as_ref() {
        Some(a) => Some(
            a.data()
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?,
        ),
        None => None,
    };

    let mut result: HashMap<SocketAddr, HashSet<String>> = HashMap::new();

    for id20 in state
        .scrapers
        .get(state.info_hash_capacity)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        for peer in match state.trackers.peers(id20).await {
            Ok(peers) => peers,
            Err(e) => {
                debug!("Failed to get peers for `{}`: {e}", id20.as_string());
                continue;
            }
        }
        .into_iter()
        .filter(|p| {
            allowlist
                .as_ref()
                .is_none_or(|data| !crate::allowlist::matches(data, p))
        }) {
            result.entry(peer).or_default().replace(id20.as_string());
        }
    }

    Ok(Json(result))
}

async fn api_allowlist(
    State(state): State<AppState>,
) -> Result<Json<Vec<String>>, (StatusCode, String)> {
    let Some(allowlist) = (*state.allowlist).as_ref() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "Allowlist is not configured".to_string(),
        ));
    };
    Ok(Json(
        allowlist
            .data()
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .lines()
            .map(ToOwned::to_owned)
            .collect(),
    ))
}

async fn api_allow(
    State(state): State<AppState>,
    Query(query): Query<HostQuery>,
) -> Result<Json<bool>, (StatusCode, String)> {
    let Some(a) = (*state.allowlist).as_ref() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "Allowlist is not configured".to_string(),
        ));
    };
    Ok(Json(
        a.allow(&query.rule)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?,
    ))
}

async fn api_disallow(
    State(state): State<AppState>,
    Query(query): Query<HostQuery>,
) -> Result<Json<bool>, (StatusCode, String)> {
    let Some(allowlist) = (*state.allowlist).as_ref() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "Allowlist is not configured".to_string(),
        ));
    };
    Ok(Json(
        allowlist
            .disallow(&query.rule)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?,
    ))
}
