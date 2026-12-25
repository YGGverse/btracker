# btracker-crawler

[![dependency status](https://deps.rs/repo/github/yggverse/btracker/status.svg?path=crates%2Fcrawler)](https://deps.rs/repo/github/yggverse/btracker?path=crates%2Fcrawler)
[![crates.io](https://img.shields.io/crates/v/btracker-crawler.svg)](https://crates.io/crates/btracker-crawler)

SSD-friendly FS crawler of BEP 48 / Full Scrape, based on [librqbit](https://github.com/ikatson/rqbit/tree/main/crates/librqbit)

> [!NOTE]
> * See also: [config.toml](https://codeberg.org/YGGverse/server/src/branch/main/etc/btracker/crawler.toml) example
> * By using OpenTracker as the index source, please make sure `FEATURES+=-DWANT_FULLSCRAPE` is enabled!
> * I2P option in development, do not use it on production!

## Build

``` bash
git clone https://github.com/YGGverse/btracker.git
cd btracker
cargo build -package btracker-crawler --features webadmin --release
sudo install target/release/btracker-crawler /usr/local/bin
```

MUSL / 64-bit with `webadmin` features:

``` bash
cargo build --package btracker-crawler \
            --features webadmin \
            --target x86_64-unknown-linux-musl \
            --release
```

## Run

``` bash
btracker-crawler --help
```

To debug:

``` bash
RUST_LOG=debug btracker-crawler
```

### Webadmin

> [!TIP]
>
> Requires `--features webadmin` and `config.webadmin` socket defined!

### API

* read
    * `/` - landing page or Web-UI (in future)
    * `/api/allowlist` - list all allowed IP hosts and `*wildcards`
    * `/api/review` - review pending (non-allowlisted) seeders
* edit
    * `/api/allow?rule={RULE}` - allow a specified IP host or `*wildcard` to be indexed
    * `/api/disallow?rule={RULE}` - disallow a specified IP host or `*wildcard` from being indexed
    * `/api/resolve?peer={IP:PORT}&hash={HASH}` - get torrent details for `hash` from the given `peer`

### Feeds

* `/rss/review` - subscribe to pending (non-allowlisted) seeders