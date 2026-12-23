use crate::passphrase::{read_profile_passphrase, validate};
use crate::pb::game_telemetry_service_client::GameTelemetryServiceClient;
use crate::pb::{
    ListTriggerableActionsRequest, TelemetryStreamRequest, TelemetryStreamResponse, TriggerGameActionRequest,
    TriggerGameActionResponse, TriggerableAction,
};
use std::path::PathBuf;
use std::time::Duration;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::interceptor::InterceptedService;
use tonic::service::Interceptor;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Status};
use tracing::{debug, info, warn};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LONGEST_RETRY: Duration = Duration::from_secs(60);

/// Where the game's telemetry server is, and how to find its passphrase.
#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    /// Sent instead of the passphrase saved in the game profile.
    pub passphrase: Option<String>,
    /// The game profile (`attributes.xml`) to read the passphrase from. Read
    /// again on every connection attempt, so a passphrase the game generates
    /// or changes is picked up without a restart.
    pub profile_path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self { host: "127.0.0.1".into(), port: 2942, passphrase: None, profile_path: None }
    }
}

/// How the connection to the game stands, for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    /// Frames are arriving.
    Connected,
    /// Nothing is answering: the game is closed, telemetry is off in its
    /// options, or the client is between attempts.
    Waiting,
    /// The game answered and refused the passphrase.
    PassphraseRefused,
    /// The game answered and is limiting how often it is called.
    RateLimited,
}

#[derive(Debug)]
pub enum Error {
    Connect(tonic::transport::Error),
    Call(Status),
    Timeout,
}

impl Error {
    fn state(&self) -> ConnectionState {
        match self {
            Error::Call(s) if matches!(s.code(), Code::Unauthenticated | Code::PermissionDenied) => {
                ConnectionState::PassphraseRefused
            }
            Error::Call(s) if s.code() == Code::ResourceExhausted => ConnectionState::RateLimited,
            _ => ConnectionState::Waiting,
        }
    }

    /// The game refused the passphrase.
    pub fn passphrase_refused(&self) -> bool {
        self.state() == ConnectionState::PassphraseRefused
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Connect(e) => write!(f, "cannot reach the game: {e}"),
            Error::Call(s) => write!(f, "the game refused the call: {:?} {}", s.code(), s.message()),
            Error::Timeout => f.write_str("the game did not answer in time"),
        }
    }
}

impl std::error::Error for Error {}

/// Adds `authorization: Bearer <passphrase>` to every call. Builds before
/// 5.0 need no passphrase, so without one no header is sent.
#[derive(Clone)]
struct Bearer(Option<MetadataValue<Ascii>>);

impl Interceptor for Bearer {
    fn call(&mut self, mut req: Request<()>) -> Result<Request<()>, Status> {
        if let Some(value) = &self.0 {
            req.metadata_mut().insert("authorization", value.clone());
        }
        Ok(req)
    }
}

type Api = GameTelemetryServiceClient<InterceptedService<Channel, Bearer>>;

/// A connection to the game's telemetry server that keeps trying for as long
/// as it runs, since the game is often simply not running.
pub struct Client {
    cfg: Config,
}

impl Client {
    pub fn new(cfg: Config) -> Self {
        Self { cfg }
    }

    /// Streams frames for as long as the future is polled, reconnecting
    /// whenever the game goes away. `on_state` hears each change of
    /// [`ConnectionState`]. Stop it by dropping the future.
    pub async fn run(
        &self,
        mut on_frame: impl FnMut(TelemetryStreamResponse),
        mut on_state: impl FnMut(ConnectionState),
    ) {
        let mut state = None;
        let mut retry = FIRST_RETRY;
        loop {
            let mut connected_now = || {
                if state != Some(ConnectionState::Connected) {
                    state = Some(ConnectionState::Connected);
                    on_state(ConnectionState::Connected);
                }
            };
            let (connected, result) = self.stream_once(&mut on_frame, &mut connected_now).await;
            let next = match &result {
                Ok(()) => ConnectionState::Waiting,
                Err(e) => e.state(),
            };
            match (&result, next) {
                (Err(_), ConnectionState::PassphraseRefused) if state != Some(next) => warn!(
                    target = %self.target(),
                    "the game refused the telemetry passphrase: copy it from Options > Comms in the game into telemetry_passphrase, or check the game profile"
                ),
                (Err(_), ConnectionState::RateLimited) if state != Some(next) => {
                    warn!(target = %self.target(), "the game is limiting telemetry calls")
                }
                (Err(e), _) => debug!(target = %self.target(), error = %e, "game telemetry unavailable"),
                (Ok(()), _) => info!(target = %self.target(), "game telemetry stream ended"),
            }
            if state != Some(next) {
                state = Some(next);
                on_state(next);
            }
            if connected {
                retry = FIRST_RETRY;
            }
            tokio::time::sleep(retry).await;
            retry = (retry * 2).min(LONGEST_RETRY);
        }
    }

    /// Connects once and streams until the stream ends. The bool says
    /// whether any frame arrived.
    async fn stream_once(
        &self,
        on_frame: &mut impl FnMut(TelemetryStreamResponse),
        on_connected: &mut impl FnMut(),
    ) -> (bool, Result<(), Error>) {
        let mut api = match self.connect().await {
            Ok(api) => api,
            Err(e) => return (false, Err(e)),
        };
        let mut stream = match api.telemetry_stream(TelemetryStreamRequest {}).await {
            Ok(response) => response.into_inner(),
            Err(status) => return (false, Err(Error::Call(status))),
        };
        let mut connected = false;
        loop {
            match stream.message().await {
                Ok(Some(frame)) => {
                    if !connected {
                        connected = true;
                        info!(target = %self.target(), "game telemetry connected");
                        on_connected();
                    }
                    on_frame(frame);
                }
                Ok(None) => return (connected, Ok(())),
                Err(status) => return (connected, Err(Error::Call(status))),
            }
        }
    }

    /// Asks the game to perform an action, as if its key were pressed (held
    /// for `hold_ms` when non-zero).
    pub async fn trigger_action(&self, action_name: &str, hold_ms: u32) -> Result<TriggerGameActionResponse, Error> {
        let mut api = self.connect().await?;
        let call = api.trigger_game_action(TriggerGameActionRequest { action_name: action_name.into(), hold_ms });
        match tokio::time::timeout(CALL_TIMEOUT, call).await {
            Ok(Ok(response)) => Ok(response.into_inner()),
            Ok(Err(status)) => Err(Error::Call(status)),
            Err(_) => Err(Error::Timeout),
        }
    }

    /// The actions the game currently lets a client trigger.
    pub async fn list_actions(&self) -> Result<Vec<TriggerableAction>, Error> {
        let mut api = self.connect().await?;
        match tokio::time::timeout(CALL_TIMEOUT, api.list_triggerable_actions(ListTriggerableActionsRequest {})).await {
            Ok(Ok(response)) => Ok(response.into_inner().actions),
            Ok(Err(status)) => Err(Error::Call(status)),
            Err(_) => Err(Error::Timeout),
        }
    }

    fn target(&self) -> String {
        format!("{}:{}", self.cfg.host, self.cfg.port)
    }

    async fn connect(&self) -> Result<Api, Error> {
        let channel = Endpoint::from_shared(format!("http://{}", self.target()))
            .map_err(Error::Connect)?
            .connect_timeout(CONNECT_TIMEOUT)
            .connect()
            .await
            .map_err(Error::Connect)?;
        let bearer = self.passphrase().and_then(|p| MetadataValue::try_from(format!("Bearer {p}")).ok());
        Ok(GameTelemetryServiceClient::with_interceptor(channel, Bearer(bearer)))
    }

    /// The configured passphrase, else the game profile's, else none. A
    /// passphrase that breaks the game's rule is not sent.
    fn passphrase(&self) -> Option<String> {
        let (passphrase, source) = match self.cfg.passphrase.as_deref() {
            Some(p) if !p.is_empty() => (p.to_string(), "config"),
            _ => {
                let path = self.cfg.profile_path.as_ref()?;
                match read_profile_passphrase(path) {
                    Ok(Some(p)) => (p, "game profile"),
                    Ok(None) => return None,
                    Err(e) => {
                        debug!(path = %path.display(), error = %e, "cannot read the telemetry passphrase from the game profile");
                        return None;
                    }
                }
            }
        };
        if passphrase.is_empty() {
            return None;
        }
        if let Err(why) = validate(&passphrase) {
            warn!(source, reason = %why, "telemetry passphrase not sent");
            return None;
        }
        Some(passphrase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passphrase::tests::{passphrase_attr, write_profile};
    use crate::pb::game_telemetry_service_server::{GameTelemetryService, GameTelemetryServiceServer};
    use crate::pb::ListTriggerableActionsResponse;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use tokio_stream::wrappers::TcpListenerStream;
    use tokio_stream::Stream;

    /// Stands in for the game: every call must carry `Bearer <want>`.
    #[derive(Clone)]
    struct FakeGame {
        want: &'static str,
        seen: Arc<Mutex<Vec<String>>>,
    }

    impl FakeGame {
        fn check<T>(&self, req: &tonic::Request<T>) -> Result<(), Status> {
            let auth: Vec<String> = req
                .metadata()
                .get_all("authorization")
                .iter()
                .map(|v| v.to_str().unwrap().to_string())
                .collect();
            *self.seen.lock().unwrap() = auth.clone();
            if auth == [format!("Bearer {}", self.want)] {
                Ok(())
            } else {
                Err(Status::unauthenticated("bad passphrase"))
            }
        }
    }

    #[tonic::async_trait]
    impl GameTelemetryService for FakeGame {
        type TelemetryStreamStream = Pin<Box<dyn Stream<Item = Result<TelemetryStreamResponse, Status>> + Send>>;

        async fn telemetry_stream(
            &self,
            req: tonic::Request<TelemetryStreamRequest>,
        ) -> Result<tonic::Response<Self::TelemetryStreamStream>, Status> {
            self.check(&req)?;
            // One frame, then the stream ends.
            let frames = tokio_stream::once(Ok(TelemetryStreamResponse::default()));
            Ok(tonic::Response::new(Box::pin(frames)))
        }

        async fn trigger_game_action(
            &self,
            req: tonic::Request<TriggerGameActionRequest>,
        ) -> Result<tonic::Response<TriggerGameActionResponse>, Status> {
            self.check(&req)?;
            Ok(tonic::Response::new(TriggerGameActionResponse::default()))
        }

        async fn list_triggerable_actions(
            &self,
            req: tonic::Request<ListTriggerableActionsRequest>,
        ) -> Result<tonic::Response<ListTriggerableActionsResponse>, Status> {
            self.check(&req)?;
            Ok(tonic::Response::new(ListTriggerableActionsResponse { actions: vec![TriggerableAction::default()] }))
        }
    }

    async fn start_fake_game(want: &'static str) -> (FakeGame, Config) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let game = FakeGame { want, seen: Arc::default() };
        let service = GameTelemetryServiceServer::new(game.clone());
        tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(service)
                .serve_with_incoming(TcpListenerStream::new(listener)),
        );
        (game, Config { port, ..Config::default() })
    }

    async fn stream_once(cfg: Config) -> (bool, Result<(), Error>) {
        let client = Client::new(cfg);
        let (mut on_frame, mut on_connected) = (|_| {}, || {});
        let run = client.stream_once(&mut on_frame, &mut on_connected);
        tokio::time::timeout(Duration::from_secs(10), run).await.expect("stream_once finished")
    }

    #[tokio::test]
    async fn sends_the_passphrase_from_the_game_profile() {
        let (_, mut cfg) = start_fake_game("pilot-vanguard-missile").await;
        cfg.profile_path = Some(write_profile("client-profile", &passphrase_attr("pilot-vanguard-missile")));
        let (connected, result) = stream_once(cfg).await;
        assert!(connected, "{result:?}");
    }

    #[tokio::test]
    async fn config_passphrase_wins_over_the_profile() {
        let (_, mut cfg) = start_fake_game("from-config").await;
        cfg.profile_path = Some(write_profile("client-override", &passphrase_attr("from-profile")));
        cfg.passphrase = Some("from-config".into());
        let (connected, result) = stream_once(cfg).await;
        assert!(connected, "{result:?}");
    }

    #[tokio::test]
    async fn wrong_passphrase_reads_as_refused() {
        let (_, mut cfg) = start_fake_game("right").await;
        cfg.passphrase = Some("wrong".into());
        let (connected, result) = stream_once(cfg).await;
        assert!(!connected);
        assert!(result.unwrap_err().passphrase_refused());
    }

    #[tokio::test]
    async fn no_passphrase_sends_no_header() {
        let (game, cfg) = start_fake_game("right").await;
        let (_, result) = stream_once(cfg).await;
        assert!(result.unwrap_err().passphrase_refused());
        assert!(game.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalid_passphrase_is_not_sent() {
        let (game, mut cfg) = start_fake_game("right").await;
        cfg.passphrase = Some(" padded ".into());
        let (_, result) = stream_once(cfg).await;
        assert!(result.unwrap_err().passphrase_refused());
        assert!(game.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_actions_sends_the_passphrase() {
        let (_, mut cfg) = start_fake_game("secret").await;
        cfg.passphrase = Some("secret".into());
        let actions = Client::new(cfg).list_actions().await.unwrap();
        assert_eq!(actions.len(), 1);
    }

    #[tokio::test]
    async fn nothing_listening_reads_as_waiting() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let (connected, result) = stream_once(Config { port, ..Config::default() }).await;
        assert!(!connected);
        assert_eq!(result.unwrap_err().state(), ConnectionState::Waiting);
    }

    #[test]
    fn status_codes_map_to_states() {
        let state = |code| Error::Call(Status::new(code, "")).state();
        assert_eq!(state(Code::Unauthenticated), ConnectionState::PassphraseRefused);
        assert_eq!(state(Code::PermissionDenied), ConnectionState::PassphraseRefused);
        assert_eq!(state(Code::ResourceExhausted), ConnectionState::RateLimited);
        assert_eq!(state(Code::Unavailable), ConnectionState::Waiting);
    }
}
