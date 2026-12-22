//! Every connection of the browser goes through here, so no page can lead it into the server's own network.

use crate::public_web::public_addresses;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub struct Proxy {
    pub address: String,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub async fn start() -> std::io::Result<Proxy> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(pass_on(stream));
        }
    });
    Ok(Proxy { address, task })
}

/// What the browser wants: the host, the port, and what to send there first.
fn wanted(head: &str) -> Option<(String, u16, Option<String>)> {
    let (first, rest) = head.split_once("\r\n")?;
    let mut words = first.split(' ');
    let (method, target) = (words.next()?, words.next()?);
    if method == "CONNECT" {
        let (host, port) = target.rsplit_once(':')?;
        return Some((host.trim_matches(['[', ']']).to_owned(), port.parse().ok()?, None));
    }
    let url = url::Url::parse(target).ok().filter(|u| u.scheme() == "http")?;
    let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
    // One request per connection, so the next one is checked again.
    let kept: String = rest.split("\r\n").filter(|l| !l.is_empty() && !["connection:", "proxy-"].iter().any(|h| l.to_ascii_lowercase().starts_with(h))).map(|l| format!("{l}\r\n")).collect();
    Some((url.host_str()?.trim_matches(['[', ']']).to_owned(), url.port_or_known_default()?, Some(format!("{method} {path} HTTP/1.1\r\n{kept}Connection: close\r\n\r\n"))))
}

async fn pass_on(mut from: TcpStream) -> Option<()> {
    let mut read = Vec::new();
    let end = loop {
        let mut part = [0; 4096];
        let n = tokio::time::timeout(Duration::from_secs(60), from.read(&mut part)).await.ok()?.ok()?;
        if n == 0 || read.len() > 256 * 1024 { return None }
        read.extend_from_slice(&part[..n]);
        if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") { break at + 4 }
    };
    let head = String::from_utf8_lossy(&read[..end]).into_owned();
    let connected = async {
        let (host, port, first) = wanted(&head)?;
        let addresses = public_addresses(&host, port).await.ok()?;
        let to = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(addresses.as_slice())).await.ok()?.ok()?;
        Some((to, first))
    };
    let Some((mut to, first)) = connected.await else {
        from.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.ok()?;
        return None;
    };
    match first {
        Some(first) => to.write_all(first.as_bytes()).await.ok()?,
        None => from.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.ok()?,
    }
    to.write_all(&read[end..]).await.ok()?;
    tokio::io::copy_bidirectional(&mut from, &mut to).await.ok()?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_connections_name_their_host() {
        assert_eq!(wanted("CONNECT a.example:443 HTTP/1.1\r\nHost: a.example:443\r\n\r\n"), Some(("a.example".into(), 443, None)));
    }

    #[test]
    fn plain_requests_are_rewritten() {
        let first = wanted("GET http://a.example/b?c=1 HTTP/1.1\r\nHost: a.example\r\nProxy-Connection: keep-alive\r\n\r\n").unwrap().2.unwrap();
        assert_eq!(first, "GET /b?c=1 HTTP/1.1\r\nHost: a.example\r\nConnection: close\r\n\r\n");
    }

    #[tokio::test]
    async fn private_addresses_are_not_reached() {
        let proxy = start().await.unwrap();
        let mut stream = TcpStream::connect(&proxy.address).await.unwrap();
        stream.write_all(b"CONNECT 127.0.0.1:80 HTTP/1.1\r\n\r\n").await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 502"));
    }
}
