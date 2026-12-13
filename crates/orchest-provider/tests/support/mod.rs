use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

pub async fn exchange(
    listener: &TcpListener,
    expected: &str,
    key: &str,
    response: &Value,
) -> Option<Value> {
    let (stream, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim_end(), format!("{expected} HTTP/1.1"));
    let mut headers = std::collections::HashMap::new();
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    assert_eq!(headers["authorization"], format!("Bearer {key}"));
    let size = headers
        .get("content-length")
        .map_or(0, |n| n.parse().unwrap());
    let request = if expected.starts_with("POST ") {
        if expected.ends_with("/image-synthesis") {
            assert_eq!(headers["x-dashscope-async"], "enable");
        }
        let mut bytes = vec![0; size];
        reader.read_exact(&mut bytes).await.unwrap();
        Some(serde_json::from_slice(&bytes).unwrap())
    } else {
        assert_eq!(size, 0);
        None
    };
    let status = if response.get("error").is_some() {
        "400 Bad Request"
    } else {
        "200 OK"
    };
    let body = response.to_string();
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    reader.get_mut().write_all(reply.as_bytes()).await.unwrap();
    request
}
