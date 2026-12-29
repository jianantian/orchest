//! Failure handling for isolated inference requests.
use crate::{ModelError, UpstreamErrorDetail};
use reqwest::{header, Response};
use std::time::{Duration, SystemTime};

pub(crate) fn transport(error: reqwest::Error) -> ModelError {
    if error.is_timeout() {
        ModelError::internal("Inference request timed out", "timeout")
    } else {
        ModelError::internal("Inference request failed", "request_failed")
    }
}

fn retry_after(headers: &header::HeaderMap) -> Option<u64> {
    let mut values = headers.get_all(header::RETRY_AFTER).iter();
    let value = values.next()?.to_str().ok()?.trim();
    if values.next().is_some() {
        return None;
    }
    if value.bytes().all(|b| b.is_ascii_digit()) {
        return value.parse().ok();
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(
        date.duration_since(SystemTime::now())
            .unwrap_or_default()
            .as_secs_f64()
            .ceil() as u64,
    )
}

async fn read_detail(mut response: Response) -> Option<UpstreamErrorDetail> {
    const LIMIT: usize = 16 * 1024;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > LIMIT - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let data = crate::wire::parse_json(std::str::from_utf8(&bytes).ok()?).ok()?;
    UpstreamErrorDetail::sanitized(data.get("error")?)
}

pub(crate) async fn rejection(response: Response) -> ModelError {
    let mut error = ModelError::internal("Inference request rejected", "http_rejection");
    error.status = Some(response.status().as_u16());
    error.retry_after_secs = retry_after(response.headers());
    // A broken body cannot replace a known status or delay headers.
    error.upstream = tokio::time::timeout(Duration::from_secs(1), read_detail(response))
        .await
        .ok()
        .flatten()
        .map(Into::into);
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::{bind_explicit, Api};
    use orchest_protocol::{ModelFailureStage, RequestOptions, StreamEvent};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    #[test]
    fn retry_dates_and_ambiguous_headers() {
        let mut headers = header::HeaderMap::new();
        for (raw, expected) in [
            ("Sun, 06 Nov 1994 08:49:37 GMT", Some(0)),
            ("+1", None),
            ("-5", None),
            ("broken", None),
            ("3", Some(3)),
        ] {
            headers.insert(header::RETRY_AFTER, raw.parse().unwrap());
            assert_eq!(retry_after(&headers), expected);
        }
        headers.append(header::RETRY_AFTER, "2".parse().unwrap());
        assert_eq!(retry_after(&headers), None);
    }

    #[tokio::test]
    async fn timeout_and_pull_stream_are_safe() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let err = reqwest::Client::new()
            .get(&root)
            .timeout(Duration::from_millis(50))
            .send()
            .await
            .unwrap_err();
        let err = transport(err);
        assert_eq!(err.diagnostic().unwrap().stage, ModelFailureStage::Timeout);
        assert!(!format!("{err:?}").contains(&root));
        for api in [Api::Messages, Api::Responses] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let root = format!("http://{}", listener.local_addr().unwrap());
            let adapter = bind_explicit(api, &root, "super-secret", "fixture").unwrap();
            let mut stream =
                crate::events(adapter.into(), vec![], vec![], RequestOptions::default());
            let server = async {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
                }
                let len = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                reader.read_exact(&mut vec![0; len]).await.unwrap();
                reader.get_mut().write_all(b"HTTP/1.1 429 Limited\r\nRetry-After: 9\r\nConnection: close\r\n\r\n{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"super-secret\"}}").await.unwrap();
            };
            let (_, event) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(server, stream.next())
            })
            .await
            .unwrap();
            let Some(StreamEvent::Error { error, fatal: true }) = event else {
                panic!("missing fatal event")
            };
            assert_eq!(
                error.diagnostic_metadata["model_failure"]["category"],
                "rate_limit_error"
            );
            assert_eq!(error.retry_after_secs, Some(9));
            assert!(!format!("{error:?}").contains("super-secret"));
        }
    }
}
