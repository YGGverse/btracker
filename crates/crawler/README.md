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

* `/` - landing page or Web-UI (in future)
* `/api/allow?rule={T}` - allow a specified IP host or `*wildcard` to be indexed
* `/api/disallow?rule={T}` - disallow a specified IP host or `*wildcard` from being indexed
* `/api/allowlist` - list all allowed IP hosts and `*wildcards`
* `/api/review` - review pending (non-allowlisted) seeders

### Feeds

* `/rss/review` - subscribe to pending (non-allowlisted) seeders