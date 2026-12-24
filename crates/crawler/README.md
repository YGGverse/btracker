# btracker-crawler

[![dependency status](https://deps.rs/repo/github/yggverse/btracker/status.svg?path=crates%2Fcrawler)](https://deps.rs/repo/github/yggverse/btracker?path=crates%2Fcrawler)
[![crates.io](https://img.shields.io/crates/v/btracker-crawler.svg)](https://crates.io/crates/btracker-crawler)

SSD-friendly FS crawler of BEP 48 / Full Scrape, based on [librqbit](https://github.com/ikatson/rqbit/tree/main/crates/librqbit)

> [!NOTE]
> * See also: [config.toml](https://codeberg.org/YGGverse/server/src/branch/main/etc/btracker/crawler.toml) example
> * By using OpenTracker as the index source, please make sure `FEATURES+=-DWANT_FULLSCRAPE` is enabled!
> * I2P option in development, do not use it on production!

## API

* `/` - landing page
* `/api/allow?host={T}` - allow a specified IP host or `*wildcard` to be indexed
* `/api/disallow?host={T}` - disallow a specified IP host or `*wildcard` from being indexed
* `/api/allowlist` - list all allowed IP hosts and `*wildcards`
* `/api/review` - review pending (non-allowlisted) seeders when the `allowlist` config option is enabled
