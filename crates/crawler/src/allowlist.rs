use anyhow::{Context, Result};
use std::{io::SeekFrom, net::SocketAddr, path::PathBuf};
use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Mutex,
};

#[cfg(feature = "webadmin")]
use {anyhow::bail, std::net::IpAddr, tokio::io::AsyncWriteExt};

pub struct Buffer(Mutex<File>);

impl Buffer {
    pub async fn init(path: &PathBuf) -> Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .await
            .with_context(|| {
                format!(
                    "Allowlist file `{}` does not exist or is not writable",
                    path.display()
                )
            })?;
        Ok(Self(Mutex::new(file)))
    }

    // getters

    pub async fn data(&self) -> Result<String> {
        let mut f = self.0.lock().await;
        f.seek(SeekFrom::Start(0)).await?;
        let mut content = String::new();
        f.read_to_string(&mut content).await?;
        Ok(content)
    }

    // setters

    #[cfg(feature = "webadmin")]
    pub async fn allow(&self, host: &str) -> Result<bool> {
        let host = host.trim();

        if !is_host_or_wildcard(host) {
            bail!("Host `{host}` must be a valid IP address or a `*suffix` wildcard");
        }

        let mut f = self.0.lock().await;

        f.seek(SeekFrom::Start(0)).await?;
        let mut content = String::new();
        f.read_to_string(&mut content).await?;

        if content.lines().any(|l| l.trim() == host) {
            return Ok(false);
        }

        let line = if !content.is_empty() {
            format!("\n{host}")
        } else {
            host.into()
        };

        f.seek(SeekFrom::End(0)).await?;
        f.write_all(line.as_bytes()).await?;
        f.flush().await?;
        Ok(true)
    }

    #[cfg(feature = "webadmin")]
    pub async fn disallow(&self, host: &str) -> Result<bool> {
        let host = host.trim();

        if !is_host_or_wildcard(host) {
            bail!("Host `{host}` must be a valid IP address or a `*suffix` wildcard");
        }

        let mut f = self.0.lock().await;

        f.seek(SeekFrom::Start(0)).await?;
        let mut content = String::new();
        f.read_to_string(&mut content).await?;

        let lines: Vec<&str> = content.lines().collect();
        let filtered: Vec<&str> = lines.iter().copied().filter(|l| l.trim() != host).collect();

        if filtered.len() == lines.len() {
            return Ok(false);
        }

        let updated = filtered.join("\n");
        f.set_len(0).await?;
        f.seek(SeekFrom::Start(0)).await?;
        f.write_all(updated.as_bytes()).await?;
        f.flush().await?;
        Ok(true)
    }
}

pub fn matches(data: &str, address: &SocketAddr) -> bool {
    data.lines().any(|l| {
        let rule = address.ip().to_string();
        if let Some(suffix) = l.strip_prefix('*') {
            rule.ends_with(suffix)
        } else {
            rule == l // exact match
        }
    })
}

// shared helpers

#[cfg(feature = "webadmin")]
fn is_host_or_wildcard(host: &str) -> bool {
    if let Some(suffix) = host.strip_prefix('*') {
        if suffix.contains(':') {
            suffix.chars().all(|c| c.is_ascii_hexdigit() || c == ':')
        } else {
            suffix.chars().all(|c| c.is_ascii_digit() || c == '.')
        }
    } else {
        host.parse::<IpAddr>().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().expect("Invalid test SocketAddr")
    }

    #[test]
    fn test_exact_match() {
        let data = "192.168.1.10\n10.0.0.1\n";

        assert!(matches(data, &addr("192.168.1.10:6881")));
        assert!(matches(data, &addr("10.0.0.1:51413")));
        assert!(!matches(data, &addr("192.168.1.11:6881")));
    }

    #[test]
    fn test_wildcard_suffix_match() {
        let data = "*.1.10\n*10.0.5\n";

        assert!(matches(data, &addr("192.168.1.10:6881")));
        assert!(matches(data, &addr("172.16.1.10:1234")));
        assert!(matches(data, &addr("192.10.0.5:6881")));
        assert!(!matches(data, &addr("192.168.2.10:6881")));
    }

    #[test]
    fn test_ipv6_support() {
        let data = "2001:db8::1\n*::dead:beef\n";

        assert!(matches(data, &addr("[2001:db8::1]:6881")));
        assert!(matches(data, &addr("[fe80::dead:beef]:6881")));
        assert!(!matches(data, &addr("[2001:db8::2]:6881")));
    }

    #[test]
    fn test_empty_data_and_blank_lines() {
        assert!(!matches("", &addr("127.0.0.1:6881")));
        assert!(!matches("\n\n\n", &addr("127.0.0.1:6881")));
    }

    #[test]
    fn test_strict_whitespace_sensitivity() {
        let data = " 192.168.1.10\n10.0.0.1 \n";

        assert!(!matches(data, &addr("192.168.1.10:6881")));
        assert!(!matches(data, &addr("10.0.0.1:6881")));
    }

    #[test]
    fn test_global_wildcard() {
        let data = "*\n";

        assert!(matches(data, &addr("127.0.0.1:6881")));
        assert!(matches(data, &addr("[::1]:6881")));
    }

    #[test]
    #[cfg(feature = "webadmin")]
    fn test_valid_exact_ips() {
        // IPv4
        assert!(is_host_or_wildcard("127.0.0.1"));
        assert!(is_host_or_wildcard("192.168.1.10"));
        assert!(is_host_or_wildcard("0.0.0.0"));

        // IPv6
        assert!(is_host_or_wildcard("::1"));
        assert!(is_host_or_wildcard(
            "202:68d0:f0d5:b88d:1d1a:555e:2f6b:3148"
        ));
        assert!(is_host_or_wildcard("2001:db8::1"));
    }

    #[test]
    #[cfg(feature = "webadmin")]
    fn test_invalid_exact_ips() {
        assert!(!is_host_or_wildcard(""));
        assert!(!is_host_or_wildcard("localhost"));
        assert!(!is_host_or_wildcard("192.168.1.999"));
        assert!(!is_host_or_wildcard("192.168.1.10:6881")); // port is not allowed
        assert!(!is_host_or_wildcard("2001:db8:::1"));
        assert!(!is_host_or_wildcard("192.168.1.*")); // trailing wildcard is not allowed
    }

    #[test]
    #[cfg(feature = "webadmin")]
    fn test_valid_wildcards() {
        // Global wildcard
        assert!(is_host_or_wildcard("*"));

        // IPv4 suffix wildcards
        assert!(is_host_or_wildcard("*.1.10"));
        assert!(is_host_or_wildcard("*10.0.5"));
        assert!(is_host_or_wildcard("*255"));

        // IPv6 hex suffix wildcards
        assert!(is_host_or_wildcard("*:dead:beef"));
        assert!(is_host_or_wildcard("*::1"));
        assert!(is_host_or_wildcard("*2f6b:3148"));
        assert!(is_host_or_wildcard("*ABCDEF:0123"));
    }

    #[test]
    #[cfg(feature = "webadmin")]
    fn test_invalid_wildcards() {
        assert!(!is_host_or_wildcard("*localhost"));
        assert!(!is_host_or_wildcard("*192.168.1.10:6881"));
        assert!(!is_host_or_wildcard("*zzzz:1234")); // non-hex chars in IPv6 suffix
        assert!(!is_host_or_wildcard("*12.34:56")); // dot mixed with colon
        assert!(!is_host_or_wildcard("*192.168.1.10\n")); // newline character
        assert!(!is_host_or_wildcard("* 192.168.1.10")); // space character
    }
}
