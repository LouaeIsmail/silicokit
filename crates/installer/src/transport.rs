use crate::error::{InstallerError, Result};
use futures_util::{Stream, StreamExt};
use std::future::Future;
use std::pin::Pin;

pub type HttpByteStream = Pin<Box<dyn Stream<Item = Result<Vec<u8>>> + Send>>;

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub url: String,
    pub bearer_token: Option<String>,
    pub range_start: Option<u64>,
}

pub struct HttpResponse {
    pub status: u16,
    pub stream: HttpByteStream,
}

impl HttpResponse {
    pub async fn collect_bytes(mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(chunk) = self.stream.next().await {
            out.extend_from_slice(&chunk?);
        }
        Ok(out)
    }

    pub async fn collect_text(self) -> Result<String> {
        let bytes = self.collect_bytes( ).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Async streaming HTTP transport abstraction (`ReqwestTransport` in production,
/// in-process mock transports in offline/sandboxed T02 integration tests).
pub trait HttpTransport: Send + Sync {
    fn get<'a>(
        &'a self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + 'a>>;
}

/// Production rustls HTTP/HTTPS transport backed by `reqwest::Client`.
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new(timeout_secs: Option<u64>) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .user_agent(format!("SilicoKit/{}", env!("CARGO_PKG_VERSION")));
        if let Some(secs) = timeout_secs {
            builder = builder.timeout(std::time::Duration::from_secs(secs));
        }
        Ok(Self {
            client: builder.build()?,
        })
    }
}

impl HttpTransport for ReqwestTransport {
    fn get<'a>(
        &'a self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + 'a>> {
        Box::pin(async move {
            let mut builder = self.client.get(&req.url);
            if let Some(token) = req.bearer_token.as_deref().filter(|t| !t.trim().is_empty()) {
                builder = builder.bearer_auth(token);
            }
            if let Some(start) = req.range_start {
                builder = builder.header(reqwest::header::RANGE, format!("bytes={start}-"));
            }
            let resp = builder.send().await?;
            let status = resp.status().as_u16();
            let stream = resp
                .bytes_stream()
                .map(|res| res.map(|b| b.to_vec()).map_err(InstallerError::from));
            Ok(HttpResponse {
                status,
                stream: Box::pin(stream),
            })
        })
    }
}
