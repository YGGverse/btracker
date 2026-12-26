use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use librqbit::{
    AddTorrent, Session, {AddTorrentOptions, AddTorrentResponse, SessionOptions},
};
use log::*;
use rss::{ChannelBuilder, GuidBuilder, ItemBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::{net::TcpListener, time};

type Allowlist = Arc<Option<crate::allowlist::Buffer>>;
type Trackers = Arc<crate::tracker::Buffer>;
type Scrapers = Arc<crate::scraper::Buffer>;

/// Global config container
#[derive(Clone)]
struct AppState {
    allowlist: Allowlist,
    scrapers: Scrapers,
    trackers: Trackers,
    info_hash_capacity: usize,
}

// GET params

#[derive(Deserialize)]
struct HostQuery {
    rule: String,
}

#[derive(Deserialize)]
struct ResolveQuery {
    hash: String,
    peer: SocketAddr,
}

// responses

#[derive(Serialize)]
struct Torrent {
    name: Option<String>,
    // @TODO other fields
}

#[derive(Serialize)]
struct ResolveResponse {
    message: String,
    torrent: Option<Torrent>,
    actions: Vec<String>,
}

pub async fn serve(
    socket: &SocketAddr,
    allowlist: Allowlist,
    scrapers: Scrapers,
    trackers: Trackers,
    info_hash_capacity: usize,
) -> Result<()> {
    axum::serve(
        TcpListener::bind(socket).await?,
        Router::new()
            .route("/", get(|| async { "Welcome to btracker-crawler API!" })) // @TODO
            .route("/api/allow", get(api_allow))
            .route("/api/allowlist", get(api_allowlist))
            .route("/api/disallow", get(api_disallow))
            .route("/api/resolve", get(api_resolve))
            .route("/api/review", get(api_review))
            .route("/rss/review", get(rss_review))
            .with_state(AppState {
                allowlist,
                info_hash_capacity,
                scrapers,
                trackers,
            })
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

// API

async fn api_review(
    state: State<AppState>,
) -> Result<Json<HashMap<SocketAddr, HashSet<String>>>, (StatusCode, String)> {
    Ok(Json(pending(&state).await?))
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

async fn api_resolve(
    Query(query): Query<ResolveQuery>,
    headers: HeaderMap,
) -> Result<Json<ResolveResponse>, (StatusCode, String)> {
    let base = base(headers);

    let actions = vec![
        // read
        format!("{base}/api/allowlist"),
        format!("{base}/api/review"),
        // edit
        format!("{base}/api/allow?rule={}", query.peer.ip()),
        format!("{base}/api/disallow?rule={}", query.peer.ip()),
    ];

    let session = Session::new_with_opts(
        PathBuf::from("/tmp"), // @TODO make it configurable or drop this option on future librqbit release
        SessionOptions {
            dht: None,
            disable_local_service_discovery: true,
            disable_trackers: true,
            disable_upload: true,
            fastresume: false,
            listen: None,
            persistence: None,
            ..SessionOptions::default()
        },
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let torrent = match time::timeout(
        Duration::from_secs(30), // @TODO make it configurable
        session.add_torrent(
            AddTorrent::from_url(format!("magnet:?xt=urn:btih:{}", query.hash)), // @TODO make it V1/V2 compatible on future librqbit release
            Some(AddTorrentOptions {
                disable_trackers: true,
                initial_peers: Some(vec![query.peer]),
                list_only: true,
                overwrite: true,
                ..Default::default()
            }),
        ),
    )
    .await
    {
        Ok(response) => match response {
            Ok(AddTorrentResponse::ListOnly(list)) => Ok(list),
            Ok(_) => unreachable!(),
            Err(e) => {
                return Ok(Json(ResolveResponse {
                    message: format!("failure: {e}"),
                    torrent: None,
                    actions,
                }));
            }
        },
        Err(e) => {
            return Ok(Json(ResolveResponse {
                message: format!("failure: {e}"),
                torrent: None,
                actions,
            }));
        }
    }?;

    session.stop().await;

    Ok(Json(ResolveResponse {
        message: "success".into(),
        torrent: Some(Torrent {
            name: torrent.info.name().map(|i| i.to_string()),
        }),
        actions,
    }))
}

// Feed

async fn rss_review(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let base = base(headers);

    let items: Vec<rss::Item> = pending(&state)
        .await?
        .into_iter()
        .map(|(peer, hashes)| {
            let ip = peer.ip().to_string();
            let ih: Vec<String> = hashes
                .into_iter()
                .map(|hash| {
                    format!(r#"<a href="{base}/api/resolve?hash={hash}&peer={peer}">{hash}</a>"#)
                })
                .collect();
            ItemBuilder::default()
                .title(Some(format!("{peer} ({} hashes)", ih.len())))
                .link(Some(format!("{base}/api/allow?rule={ip}")))
                .guid(Some(
                    GuidBuilder::default().value(ip).permalink(false).build(),
                ))
                .description(Some(ih.join("<br/>")))
                .build()
        })
        .collect();

    Ok((
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        ChannelBuilder::default()
            .title("btracker-crawler: pending approval")
            .link(format!("{base}/rss/review"))
            .description("Non-allowlisted seeders awaiting moderation")
            .items(items)
            .build()
            .to_string(),
    ))
}

// Shared helpers

async fn pending(
    state: &AppState,
) -> Result<HashMap<SocketAddr, HashSet<String>>, (StatusCode, String)> {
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

    Ok(result)
}

fn base(headers: HeaderMap) -> String {
    format!(
        "{}://{}",
        headers
            .get("x-forwarded-proto")
            .and_then(|p| p.to_str().ok())
            .unwrap_or("http"),
        headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or("localhost")
    )
}
