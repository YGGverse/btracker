use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
};
use serde::Deserialize;
use std::{convert::Infallible, net::SocketAddr};

pub struct Base(pub String);

impl<S> FromRequestParts<S> for Base
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let proto = parts
            .headers
            .get("x-forwarded-proto")
            .and_then(|p| p.to_str().ok())
            .unwrap_or("http");

        let host = parts
            .headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or("localhost");

        Ok(Base(format!("{proto}://{host}")))
    }
}

#[derive(Deserialize)]
pub struct HostQuery {
    pub rule: String,
}

#[derive(Deserialize)]
pub struct ResolveQuery {
    pub hash: String,
    pub peer: SocketAddr,
}
