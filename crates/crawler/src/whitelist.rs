use anyhow::{Context, Result};
use std::{io::SeekFrom, net::SocketAddr, path::PathBuf};
use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Mutex,
};

pub struct Buffer(Mutex<File>);

impl Buffer {
    pub async fn init(path: &PathBuf) -> Result<Self> {
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .read(true)
            .open(path)
            .await
            .with_context(|| {
                format!(
                    "Whitelist file `{}` does not exist or is not writable",
                    path.display()
                )
            })?;
        Ok(Self(Mutex::new(file)))
    }

    pub async fn data(&self) -> Result<String> {
        let mut f = self.0.lock().await;
        f.seek(SeekFrom::Start(0)).await?;
        let mut content = String::new();
        f.read_to_string(&mut content).await?;
        Ok(content)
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
}
