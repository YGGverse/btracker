use serde::Serialize;

#[derive(Serialize)]
pub struct Torrent {
    pub name: Option<String>,
    // @TODO other fields
}

#[derive(Serialize)]
pub struct ResolveResponse {
    pub message: String,
    pub torrent: Option<Torrent>,
    pub actions: Vec<String>,
}
