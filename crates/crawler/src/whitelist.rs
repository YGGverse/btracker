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
            .read(true)
            .append(true)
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

pub fn contains(data: &str, address: &SocketAddr) -> bool {
    let lines: Vec<&str> = data.lines().collect();
    lines.contains(&address.ip().to_string().as_str())
}
