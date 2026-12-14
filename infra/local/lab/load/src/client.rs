use crate::policy;
use anyhow::{ensure, Context, Result};
use futures_util::StreamExt;
use reqwest::{header, Client, Method, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::net::TcpStream;
use tokio_rustls::{
    rustls::{
        pki_types::{pem::PemObject, CertificateDer},
        ClientConfig, RootCertStore,
    },
    TlsConnector,
};
use tokio_tungstenite::{
    client_async,
    tungstenite::{Error, Message},
};

const HOST: &str = "lean4human.test";
const ORIGIN: &str = "https://lean4human.test:18443";
const LOCAL: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 18443);
pub const TIMEOUT: Duration = Duration::from_secs(22);
pub type Socket = tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;
pub const HOT: &str = "/api/v1/problems/hot/live?locale=zh";
pub const RECEIPTS: &str = "/api/v1/problems/receipts/live";

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Voter {
    problem_id: String,
    cookie: String,
    subject: String,
}

#[derive(Deserialize, Serialize, Copy, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Vote {
    pub vote_count: u64,
    pub voted: bool,
}

#[derive(Clone)]
pub struct Lab {
    client: Client,
    tls: TlsConnector,
    voter: Option<Voter>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Problems,
    Search,
    Works,
    Threads,
    Health,
    Vote,
    Hot,
    Receipts,
    DispatchDenied,
}

impl Route {
    // verus-boundary 174366aade249ced3b01fdab5ceb177a53758f6eff5adb2fe8c6ee2661480a7a Map each fixed workload slot to a protocol operation after the verified vote_slot decision.
    pub fn sample(n: u64, authenticated: bool) -> Self {
        match n % 16 {
            slot if policy::vote_slot(slot, authenticated) => Self::Vote,
            1 | 7 | 11 => Self::Works,
            2 | 12 => Self::Threads,
            3 => Self::Hot,
            4 | 13 => Self::Search,
            5 => Self::Receipts,
            8 => Self::DispatchDenied,
            9 => Self::Health,
            _ => Self::Problems,
        }
    }

    // verus-boundary 4644f8c01472a71f64cd2ab23c663e827e3f7ddbd971728d6da803b7d41aa817 Decode the fixture identifiers and endpoint JSON, applying receipt to the bounded feed window.
    pub fn valid(self, json: &Value) -> bool {
        match self {
            Self::Problems | Self::Search => json["problems"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["problemId"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("L4H-20261207-120000-ABCD-"))
                })
            }),
            Self::Hot => json["problems"].is_array(),
            Self::Threads => json["threads"].is_array(),
            Self::Works => json["works"].is_array() && json["total"].is_u64(),
            Self::Health => json["status"] == "ok",
            Self::Receipts => {
                let (Some(ids), Some(sequence)) =
                    (json["problemIds"].as_array(), json["sequence"].as_u64())
                else {
                    return false;
                };
                policy::receipt(
                    sequence,
                    ids.len() as u64,
                    json["epoch"].as_str().is_some_and(|s| s.len() == 36),
                    ids.iter()
                        .all(|v| v.as_str().is_some_and(|s| s.starts_with("L4H-"))),
                )
            }
            Self::Vote | Self::DispatchDenied => false,
        }
    }
}

impl Lab {
    // verus-boundary 7336cd193d7618c87104474558fff931a7ebb3bab019ced67535b734653cbc24 Read the replacement cookie from the fixture and pass its original subject and problem comparisons to renewal.
    pub fn renew(&mut self, path: &str) -> Result<()> {
        let next: Voter =
            serde_json::from_slice(&fs::read(path)?).context("invalid voter fixture")?;
        let active = self.voter.as_mut().context("missing initial voter")?;
        ensure!(
            policy::renewal(
                active.subject == next.subject,
                active.problem_id == next.problem_id,
                !next.cookie.is_empty()
            ),
            "refusing a different lab account, problem or missing cookie"
        );
        active.cookie = next.cookie;
        Ok(())
    }
    // verus-boundary 632c0b9dc656140e1cc668f16d949c21300e661b8dc4499cdd86b9fdd70179ef Read the voter and CA files and configure loopback-only HTTP and WebSocket clients.
    pub fn open(ca: &str, voter: Option<&str>) -> Result<Self> {
        let pem = fs::read(ca).context("read lab CA")?;
        let root = CertificateDer::from_pem_slice(&pem)?;
        let mut roots = RootCertStore::empty();
        roots.add(root)?;
        let config = ClientConfig::builder_with_provider(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().into(),
        )
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .resolve(HOST, LOCAL)
            .use_preconfigured_tls(config.clone())
            .timeout(TIMEOUT)
            .build()?;
        let voter = voter
            .map(|path| -> Result<Voter> {
                let v: Voter =
                    serde_json::from_slice(&fs::read(path)?).context("invalid voter fixture")?;
                ensure!(
                    !v.cookie.is_empty()
                        && !v.subject.is_empty()
                        && !v.problem_id.is_empty()
                        && v.problem_id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                    "invalid voter fields"
                );
                Ok(v)
            })
            .transpose()?;
        Ok(Self {
            client,
            tls: TlsConnector::from(Arc::new(config)),
            voter,
        })
    }

    // verus-boundary 1c23c8ff9cebd95df9a4a0c1f0912deac43be870d154ed0bf8715db238cba81c Build the authenticated ballot HTTP request with the fixture's original subject.
    fn ballot(&self, method: Method) -> Result<RequestBuilder> {
        let voter = self.voter.as_ref().context("missing voter fixture")?;
        Ok(self
            .client
            .request(
                method,
                format!("{ORIGIN}/api/v1/problems/{}/vote", voter.problem_id),
            )
            .header(header::COOKIE, &voter.cookie)
            .header(header::ORIGIN, ORIGIN)
            .header("x-chrono-expected-subject", &voter.subject))
    }

    // verus-boundary ad49b9fcb67338e8ebedbeacaec28fcf5ea5bf3606b8e3c65df5b3157e3f4ed1 Fetch and deserialize the authenticated vote summary before and after each load phase.
    pub async fn vote(&self) -> Result<Option<Vote>> {
        if self.voter.is_none() {
            return Ok(None);
        }
        let response = self.ballot(Method::GET)?.send().await?;
        ensure!(
            response.status() == 200,
            "vote read-back HTTP {}",
            response.status()
        );
        Ok(Some(response.json().await?))
    }

    /// Return the actual HTTP status and business validity separately.
    // verus-boundary cbdf495a2db796a8d19d96065e268ba719664728f9c91929726089ebbdb5479a Send the selected operation and decode its status, empty ballot receipt or JSON response.
    pub async fn send(&self, route: Route) -> Result<(u16, bool)> {
        let request = match route {
            Route::Problems => self
                .client
                .get(format!("{ORIGIN}/api/v1/problems?locale=zh")),
            Route::Search => self
                .client
                .get(format!("{ORIGIN}/api/v1/problems?q=Arithmetic")),
            Route::Works => self
                .client
                .get(format!("{ORIGIN}/api/v1/paper-works?locale=zh")),
            Route::Threads => self.client.get(format!("{ORIGIN}/api/v1/threads")),
            Route::Health => self.client.get(format!("{ORIGIN}/api/healthz")),
            Route::Vote => self.ballot(Method::PUT)?,
            Route::Hot => return self.socket(route, HOT).await,
            Route::Receipts => return self.socket(route, RECEIPTS).await,
            Route::DispatchDenied => return self.socket(route, "/api/v1/research/dispatch").await,
        };
        let response = request.send().await?;
        let code = response.status().as_u16();
        let body = response.bytes().await?;
        let valid = if route == Route::Vote {
            code == 204 && body.is_empty()
        } else {
            code == 200 && serde_json::from_slice(&body).is_ok_and(|json| route.valid(&json))
        };
        Ok((code, valid))
    }

    // verus-boundary ad1baf19e492b0729476d0022f3fe242ea9c172b49f7ebfcc1cc79c7cb29b756 Connect TCP to loopback, verify lab TLS and upgrade the selected WebSocket path.
    pub async fn connect(&self, path: &str) -> Result<Socket, Error> {
        let tcp = TcpStream::connect(LOCAL).await?;
        let stream = self
            .tls
            .connect(HOST.try_into().expect("fixed lab DNS name"), tcp)
            .await?;
        Ok(client_async(format!("wss://{HOST}:18443{path}"), stream)
            .await?
            .0)
    }

    // verus-boundary 7a24245260f8fcc056ccb1fd971c30c115e75875aa2bd82527e26ff6473e5a15 Decode the HTTP denial or first WebSocket snapshot, then close the short-lived client.
    async fn socket(&self, route: Route, path: &str) -> Result<(u16, bool)> {
        let mut socket = match self.connect(path).await {
            Ok(socket) => socket,
            Err(Error::Http(response)) => {
                let status = response.status().as_u16();
                return Ok((status, route == Route::DispatchDenied && status == 401));
            }
            Err(err) => return Err(err.into()),
        };
        if route == Route::DispatchDenied {
            return Ok((101, false));
        }
        let frame = socket.next().await.context("no snapshot")??;
        let valid = matches!(frame, Message::Text(_))
            && serde_json::from_slice(&frame.into_data()).is_ok_and(|json| route.valid(&json));
        socket.close(None).await?;
        Ok((101, valid))
    }
}
