//! "Connect to SC Bridge": the browser sign-in that hands this companion a
//! session token, the same flow as the Go build.
//!
//! 1. Listen on a random port on 127.0.0.1 and make a random `state`.
//! 2. Open `<site>/companion/connect?port=<port>&state=<state>` in the
//!    browser, where the player signs in.
//! 3. SC Bridge sends the browser to `http://127.0.0.1:<port>/callback?token=..&state=..`.
//!    A matching state gives the token; the browser is sent on to
//!    `<site>/companion/connected`.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How long the player has to finish signing in.
pub const TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Listen(String),
    StateMismatch,
    MissingToken,
    TimedOut,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Listen(e) => write!(f, "couldn't listen for the sign-in: {e}"),
            Error::StateMismatch => f.write_str("the sign-in reply didn't match this request"),
            Error::MissingToken => f.write_str("the sign-in reply had no token"),
            Error::TimedOut => f.write_str("sign-in timed out after 5 minutes"),
        }
    }
}

impl std::error::Error for Error {}

pub struct OAuthFlow {
    listener: TcpListener,
    state: String,
    site: String,
}

impl OAuthFlow {
    /// Starts listening. `endpoint` is the API base, such as `https://scbridge.app/api`.
    pub async fn new(endpoint: &str) -> Result<Self, Error> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| Error::Listen(e.to_string()))?;
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| Error::Listen(e.to_string()))?;
        let state = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self { listener, state, site: site_of(endpoint).to_string() })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// The page to open in the player's browser.
    pub fn connect_url(&self) -> String {
        format!("{}/companion/connect?port={}&state={}", self.site, self.port(), self.state)
    }

    /// Waits for the browser to come back, up to [`TIMEOUT`], and returns the token.
    pub async fn wait(self) -> Result<String, Error> {
        self.wait_for(TIMEOUT).await
    }

    async fn wait_for(self, timeout: Duration) -> Result<String, Error> {
        tokio::time::timeout(timeout, async {
            loop {
                let Ok((stream, _)) = self.listener.accept().await else { continue };
                // Anything other than a callback (a favicon request, a probe)
                // is answered and ignored; the first callback settles it.
                if let Some(result) = self.answer(stream).await {
                    return result;
                }
            }
        })
        .await
        .unwrap_or(Err(Error::TimedOut))
    }

    async fn answer(&self, mut stream: TcpStream) -> Option<Result<String, Error>> {
        let target = read_request_target(&mut stream).await?;
        let Some(query) = target.strip_prefix("/callback") else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            return None;
        };
        let (mut token, mut state) = (String::new(), String::new());
        for (k, v) in url::form_urlencoded::parse(query.trim_start_matches('?').as_bytes()) {
            match k.as_ref() {
                "token" => token = v.into_owned(),
                "state" => state = v.into_owned(),
                _ => {}
            }
        }
        let result = if state != self.state {
            Err(Error::StateMismatch)
        } else if token.is_empty() {
            Err(Error::MissingToken)
        } else {
            Ok(token)
        };
        let reply = match &result {
            Ok(_) => format!(
                "HTTP/1.1 302 Found\r\nLocation: {}/companion/connected\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                self.site
            ),
            Err(e) => format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{e}",
                e.to_string().len()
            ),
        };
        let _ = stream.write_all(reply.as_bytes()).await;
        Some(result)
    }
}

/// The site for an API base: `https://scbridge.app/api` gives `https://scbridge.app`.
fn site_of(endpoint: &str) -> &str {
    endpoint.strip_suffix("/api").unwrap_or(endpoint)
}

/// The target of a `GET <target> HTTP/1.1` request, read within 10 seconds.
async fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let read = async {
        let mut chunk = [0u8; 1024];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        Some(())
    };
    tokio::time::timeout(Duration::from_secs(10), read).await.ok()??;
    let line = String::from_utf8_lossy(&buf).lines().next()?.to_string();
    let mut parts = line.split(' ');
    (parts.next()? == "GET").then_some(())?;
    parts.next().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(port: u16, target: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).await.unwrap();
        reply
    }

    fn state_of(flow: &OAuthFlow) -> String {
        flow.state.clone()
    }

    #[tokio::test]
    async fn good_callback_gives_the_token_and_redirects() {
        let flow = OAuthFlow::new("https://scbridge.app/api").await.unwrap();
        let (port, state) = (flow.port(), state_of(&flow));
        assert_eq!(flow.connect_url(), format!("https://scbridge.app/companion/connect?port={port}&state={state}"));
        let waiting = tokio::spawn(flow.wait_for(Duration::from_secs(5)));

        assert!(get(port, "/favicon.ico").await.starts_with("HTTP/1.1 404"));
        let reply = get(port, &format!("/callback?token=a%2Bb%3D&state={state}")).await;
        assert!(reply.contains("Location: https://scbridge.app/companion/connected"));
        assert_eq!(waiting.await.unwrap(), Ok("a+b=".to_string()));
    }

    #[tokio::test]
    async fn wrong_state_is_refused() {
        let flow = OAuthFlow::new("https://scbridge.app/api").await.unwrap();
        let port = flow.port();
        let waiting = tokio::spawn(flow.wait_for(Duration::from_secs(5)));
        assert!(get(port, "/callback?token=t&state=nope").await.starts_with("HTTP/1.1 400"));
        assert_eq!(waiting.await.unwrap(), Err(Error::StateMismatch));
    }

    #[tokio::test]
    async fn missing_token_is_refused() {
        let flow = OAuthFlow::new("https://scbridge.app/api").await.unwrap();
        let (port, state) = (flow.port(), state_of(&flow));
        let waiting = tokio::spawn(flow.wait_for(Duration::from_secs(5)));
        get(port, &format!("/callback?state={state}")).await;
        assert_eq!(waiting.await.unwrap(), Err(Error::MissingToken));
    }

    #[tokio::test]
    async fn gives_up_after_the_timeout() {
        let flow = OAuthFlow::new("https://scbridge.app/api").await.unwrap();
        assert_eq!(flow.wait_for(Duration::from_millis(50)).await, Err(Error::TimedOut));
    }
}
