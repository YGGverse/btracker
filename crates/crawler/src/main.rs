mod allowlist;
mod config;
mod opt;
mod scraper;
mod tracker;
mod udp;

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::get,
};
use btpeer::http::query::Scrape;
use btracker_fs::crawler::Storage;
use chrono::{Local, Utc};
use clap::Parser;
use config::Config;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, Session, SessionOptions,
    limits::LimitsConfig,
};
use log::*;
use opt::Opt;
use regex::Regex;
use scraper::Scraper;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    num::NonZero,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{net::TcpListener, sync::RwLock, time};
use tracker::Tracker;

type Allowlist = Arc<Option<allowlist::Buffer>>;
type Trackers = Arc<tracker::Buffer>;
type Scrapers = Arc<scraper::Buffer>;

#[derive(Clone)]
struct AppState {
    allowlist: Allowlist,
    scrapers: Scrapers,
    trackers: Trackers,
    info_hash_capacity: usize,
}

#[derive(Deserialize)]
struct HostQuery {
    host: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    // debug
    if std::env::var("RUST_LOG").is_ok() {
        use tracing_subscriber::{EnvFilter, fmt::*};
        struct T;
        impl time::FormatTime for T {
            fn format_time(&self, w: &mut format::Writer<'_>) -> std::fmt::Result {
                write!(w, "{}", Local::now())
            }
        }
        fmt()
            .with_env_filter(EnvFilter::from_default_env())
            .with_timer(T)
            .init()
    }

    // init daemon components
    let time_init = Local::now();

    let opt = Opt::parse();
    let config: Config = toml::from_str(&std::fs::read_to_string(&opt.config).unwrap()).unwrap();

    let preload = Storage::init(
        config.preload.path,
        config.preload.regex.map(|r| Regex::new(&r).unwrap()),
        config.preload.max_filecount,
        config.preload.max_filesize,
    )
    .unwrap();

    let allowlist = Arc::new(match config.allowlist {
        Some(a) => {
            if config.tracker.announce_i2p.is_some() {
                todo!("The allowlist feature does not apply to the I2P network!")
            }
            let buffer = allowlist::Buffer::init(&a).await.unwrap();
            info!("connected allowlist `{}`", a.display());
            Some(buffer)
        }
        None => None,
    });

    // init info-hash sources
    let mut scrape = Vec::with_capacity(config.tracker.scrape.len());
    for i in config.tracker.scrape {
        if !i.url.scheme().starts_with("http") {
            panic!("Unexpected scrape scheme!")
        }
        if i.url.host_str().unwrap().ends_with(".i2p") {
            todo!("I2P scrape source yet not supported!")
        }
        info!(
            "init full-scrape HTTP source {}, proxy: {:?}",
            i.url, i.proxy_url
        );
        scrape.push(Scraper {
            proxy: i.proxy_url,
            query: Scrape::new(i.url.as_str(), None)?,
            timeout: Duration::from_secs(i.timeout),
            headers: i.headers,
        })
    }

    let scrapers_buf = Arc::new(scraper::Buffer(scrape));

    // init announce trackers (resolves librqbit peers with custom logic)
    let mut trackers = Vec::with_capacity(
        config.tracker.announce_http.len()
            + config.tracker.announce_udp.len()
            + config
                .tracker
                .announce_i2p
                .as_ref()
                .map(|a| a.len())
                .unwrap_or_default(),
    );
    for i in config.tracker.announce_http {
        if !i.url.scheme().starts_with("http") {
            panic!("Unexpected scrape scheme!")
        }
        if i.url.host_str().unwrap().ends_with(".i2p") {
            todo!("I2P scrape source yet not supported!")
        }
        info!(
            "init HTTP announce tracker {} with client port {}, proxy: {:?}",
            i.url, i.announce_port, i.proxy_url
        );
        trackers.push(Tracker::Http {
            headers: i.headers,
            peers_limit: i.peers_limit,
            announce_port: i.announce_port,
            proxy: i.proxy_url,
            timeout: Duration::from_secs(i.timeout),
            url: i.url,
        })
    }
    for i in config.tracker.announce_udp {
        info!(
            "init UDP announce tracker {} with client port {}",
            i.socket, i.announce_port
        );
        trackers.push(Tracker::Udp {
            announce_port: i.announce_port,
            peers_limit: i.peers_limit,
            server: udp::server_for_socket(&i.socket, i.timeout)?,
            socket: i.socket,
        })
    }

    // init virtual sockets index for  I2P / SAM
    let virtual_peers = Arc::new(RwLock::new(HashMap::new()));
    // init I2P trackers, if exists
    if let Some(a) = config.tracker.announce_i2p {
        use yosemite::{Session, SessionOptions};
        for i in a {
            if !i.url.scheme().starts_with("http") {
                todo!("HTTP trackers only!")
            }
            info!("init I2P tracker {}, proxy: {:?}", i.url, i.proxy_url);
            trackers.push(Tracker::I2p {
                headers: i.headers,
                loopback: i.loopback_host,
                proxy: i.proxy_url,
                announce_timeout: Duration::from_secs(i.timeout),
                peer_connect_timeout: Duration::from_secs(
                    config.timeout.i2p_peer_connect_timeout_seconds,
                ),
                url: i.url,
                announce_port: i.announce_port,
                peers_limit: i.peers_limit,
                sam_session: Arc::new(RwLock::new(
                    Session::new(SessionOptions {
                        inbound_len: i.inbound_len,
                        outbound_len: i.outbound_len,
                        ..SessionOptions::default()
                    })
                    .await?,
                )),
                peers_map: virtual_peers.clone(),
            })
        }
    }

    let trackers_buf = Arc::new(tracker::Buffer(trackers));

    // init web-api
    tokio::spawn({
        let scrapers_buf = scrapers_buf.clone();
        let trackers_buf = trackers_buf.clone();
        let allowlist = allowlist.clone();
        async move {
            let listener = TcpListener::bind(config.webadmin_api).await.unwrap();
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
                        info_hash_capacity: config.info_hash_capacity,
                        scrapers: scrapers_buf,
                        trackers: trackers_buf,
                    })
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        }
    });

    // init ban list to skip unresolvable info-hashes between the queue iterations
    let mut ban = HashSet::with_capacity(config.info_hash_capacity);

    // start the crawler
    info!("crawler started");
    loop {
        let time_queue = Local::now();
        debug!("queue crawl begin...");

        // Cleanup inactive I2P sessions if exists
        virtual_peers.write().await.retain(|b32, s| {
            if (Utc::now().timestamp() as u64).saturating_sub(s.last_active.load(Ordering::Relaxed))
                > config.timeout.cleanup_inactive_i2p_session_seconds
            {
                debug!(
                    "I2P session {b32} is inactive; aborting handler on {}",
                    s.socket
                );
                s.handler.abort();
                false
            } else {
                true
            }
        });

        // Please, note:
        // * it's important to start new `Session` inside the crawler loop:
        //   https://github.com/ikatson/rqbit/issues/481
        // * when fix and after starting it once (outside the loop),
        //   remove also each torrent after resolve it with `session.delete`, to prevent impl panic (see `single-session` branch)
        let session = Session::new_with_opts(
            preload.root().clone(),
            SessionOptions {
                bind_device_name: config.bind_device_name.clone(),
                blocklist_url: config.blocklist_url.as_ref().map(|b| b.to_string()),
                listen: None,
                connect: Some(ConnectionOptions {
                    proxy_url: config.proxy_url.as_ref().map(|u| u.to_string()),
                    ..ConnectionOptions::default()
                }),
                dht: None,
                disable_local_service_discovery: true,
                disable_upload: true,
                fastresume: false,
                persistence: None,
                ratelimits: LimitsConfig {
                    download_bps: config.download_limit.and_then(NonZero::new),
                    ..LimitsConfig::default()
                },
                trackers: HashSet::new(), // we're resolving peers manually
                ..SessionOptions::default()
            },
        )
        .await?;

        // build unique ID index from the multiple info-hash sources
        let queue = scrapers_buf.get(config.info_hash_capacity).await?;
        // clean up nonexistent ban entries from the memory pool
        ban.retain(|i| {
            let is_retain = queue.contains(i);
            if !is_retain {
                debug!(
                    "remove {} from the ban list, as it is no longer available in the source.",
                    i.as_string()
                )
            }
            is_retain
        });

        debug!(
            "fetched {} unique hashes, banned: {}.",
            queue.len(),
            ban.len()
        );

        // handle
        for i in queue {
            // convert to string once
            let h = i.as_string();
            if preload.contains_torrent(&h)? {
                debug!("torrent {h} exists, skip.");
                continue;
            }

            // skip banned entry, remove it from the ban list to retry on the next iteration
            if ban.remove(&i) {
                debug!("torrent {h} is banned, skip.");
                continue;
            }

            debug!("resolve {h}...");

            // discover unique peers first
            let initial_peers = match trackers_buf.peers(i).await {
                Ok(mut peers) => {
                    if let Some(ref a) = *allowlist {
                        debug!("peers count on trackers: {}", peers.len());
                        let data = a.data().await.unwrap();
                        peers.retain(|peer| allowlist::matches(&data, peer));
                        debug!("Allowlist peers count: {}", peers.len());
                    }
                    if let Some(ref p) = config.initial_peers {
                        debug!("forcefully extend with {} peers ({p:?})", p.len());
                        peers.extend(p);
                    }
                    if peers.is_empty() {
                        debug!("could not find peers for torrent {h}, skip.");
                        continue;
                    } else {
                        let l = peers.len();
                        debug!("collected {l} peers for torrent {h}.");
                        peers
                    }
                }
                Err(e) => {
                    debug!("could not get active peers for torrent {h}: {e}, skip.");
                    continue;
                }
            };

            // make sure the list is not empty as unexpected here
            assert!(!initial_peers.is_empty());

            // run the crawler in single thread for performance reasons,
            // use `timeout` argument option to skip the dead connections.
            match time::timeout(
                Duration::from_secs(config.timeout.add_torrent_seconds),
                session.add_torrent(
                    AddTorrent::from_url(trackers_buf.magnet(&h)),
                    Some(AddTorrentOptions {
                        paused: true, // continue after `only_files` update
                        overwrite: true,
                        disable_trackers: true, // we're resolving peers manually
                        initial_peers: Some(initial_peers.into_iter().collect()),
                        list_only: preload.regex.is_none(),
                        // the destination folder to preload files match `preload_regex`
                        // * e.g. images for audio albums
                        output_folder: preload.tmp_dir(&h, true)?.to_str().map(|s| s.to_string()),
                        ..Default::default()
                    }),
                ),
            )
            .await
            {
                Ok(r) => match r {
                    Ok(AddTorrentResponse::ListOnly(l)) => {
                        assert!(preload.regex.is_none());
                        debug!("persist bytes for torrent file {h}...");
                        preload.commit(&h, l.torrent_bytes.to_vec(), None)?;
                        info!("torrent {h} resolved.")
                    }
                    Ok(AddTorrentResponse::Added(_, mt)) => {
                        assert!(preload.regex.is_some());
                        assert!(mt.is_paused());
                        let mut keep_files = HashSet::with_capacity(
                            config.preload.max_filecount.unwrap_or_default(),
                        );
                        let mut only_files = HashSet::with_capacity(
                            config.preload.max_filecount.unwrap_or_default(),
                        );
                        mt.wait_until_initialized().await?;
                        let bytes = mt.with_metadata(|m| {
                                for (id, info) in m.file_infos.iter().enumerate() {
                                    if preload.regex.as_ref().is_some_and(|r| {
                                        !r.is_match(&info.relative_filename.to_string_lossy())
                                    }) {
                                        debug!("regex filter match: skip {id} for {h} at {}",
                                        info.relative_filename.to_string_lossy());
                                        continue;
                                    }
                                    if preload.max_filesize.is_some_and(|limit| info.len > limit) {
                                        debug!(
                                            "file size ({}) limit reached, skip file {id} for {h} at {}",
                                            info.len,
                                            info.relative_filename.to_string_lossy()
                                        );
                                        continue;
                                    }
                                    if preload
                                        .max_filecount
                                        .is_some_and(|limit| only_files.len() + 1 > limit)
                                    {
                                        debug!(
                                            "file count limit ({}) reached, skip file {id} for {h} at {} (and other files after it)",
                                            only_files.len(),
                                            info.relative_filename.to_string_lossy()
                                        );
                                        break;
                                    }
                                    debug!(
                                        "keep file {id} for {h} as {}",
                                        info.relative_filename.to_string_lossy()
                                    );
                                    assert!(keep_files.insert(info.relative_filename.clone()));
                                    assert!(only_files.insert(id))
                                }
                                m.torrent_bytes.to_vec()
                            })?;
                        session.update_only_files(&mt, &only_files).await?;
                        session.unpause(&mt).await?;
                        debug!("begin torrent {h} preload...");
                        if let Err(e) = time::timeout(
                            Duration::from_secs(config.timeout.torrent_preload_seconds),
                            mt.wait_until_completed(),
                        )
                        .await
                        {
                            // No ban here because heavy torrents get repeating in queue and overload the CPU without any chance to success
                            // Find a way to handle torrents with slow peers or large amounts of data.
                            // This solution works even if we lose the preview content; it only drops a warning (@TODO reminder)
                            warn!("preload torrent data for {h} failed ({e}), save metadata only.");
                            preload.commit(&h, bytes, None)?;
                            continue;
                        }
                        debug!("torrent {h} preload completed.");
                        // persist torrent bytes and preloaded content,
                        // cleanup tmp (see rqbit#408)
                        debug!("persist torrent {h} with {} files...", keep_files.len());
                        preload.commit(&h, bytes, Some(keep_files))?;
                        info!("torrent {h} resolved.")
                    }
                    Ok(_) => unreachable!(),
                    Err(e) => {
                        debug!("failed to resolve torrent {h}: {e}, ban temporarily.");
                        assert!(ban.insert(i))
                    }
                },
                Err(e) => {
                    debug!(
                        "skip awaiting the completion of adding torrent {h} ({e}), ban temporarily."
                    );
                    assert!(ban.insert(i))
                }
            }
        }
        session.stop().await;
        debug!(
            "queue completed at {time_queue} (time: {} / uptime: {} / banned: {}) await {} seconds to continue...",
            Local::now()
                .signed_duration_since(time_queue)
                .as_seconds_f32(),
            Local::now()
                .signed_duration_since(time_init)
                .as_seconds_f32(),
            ban.len(),
            config.sleep_seconds
        );
        std::thread::sleep(Duration::from_secs(config.sleep_seconds))
    }
}

// API features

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
                .is_none_or(|data| !allowlist::matches(data, p))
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
        a.allow(&query.host)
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
            .disallow(&query.host)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?,
    ))
}
