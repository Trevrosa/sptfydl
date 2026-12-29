use std::sync::atomic::{AtomicU16, Ordering};

use http::Extensions;
use reqwest::{Request, Response};
use reqwest_middleware::{Middleware, Next, Result};

pub struct SpotifyApiTracker;

pub static REQUESTS: AtomicU16 = AtomicU16::new(0);

#[async_trait::async_trait]
impl Middleware for SpotifyApiTracker {
    async fn handle(
        &self,
        req: Request,
        exts: &mut Extensions,
        next: Next<'_>,
    ) -> Result<Response> {
        if req.url().domain().is_some_and(|d| d == "api.spotify.com") {
            REQUESTS.fetch_add(1, Ordering::Relaxed);
        }
        next.run(req, exts).await
    }
}
