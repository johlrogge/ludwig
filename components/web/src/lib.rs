//! The daemon's HTTP side. The contract with the page is
//! `components/page/web/src/api.ts`.
//!
//! It has two doors. On this computer, [`Door::Local`], there is no login: what keeps other
//! web sites open in the same browser out is [`only_this_page`]. On the network,
//! [`Door::Lan`], the same holds over HTTPS, and [`only_paired`] keeps out every device
//! that hasn't paired.

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::PathRejection;
use axum::extract::{Extension, Path, Request, State};
use axum::http::header::{
    ACCEPT, CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST, HeaderName,
    HeaderValue, ORIGIN, SET_COOKIE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bus::{ErrandId, Filled, MessageId, PartAnswer, PartNo, Refusal, RepoName};
use devices::{DeviceId, DeviceName, PairError, Token};
use hub::{DraftsError, Hub, HubError, RunError, View, WorkError};
use issue::IssueNumber;
use runner::{Conversation, RunId, RunnerError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::WatchStream;

/// For the page and everything else that doesn't bring a policy of its own.
const PAGE_POLICY: HeaderValue = HeaderValue::from_static("frame-ancestors 'none'");

/// A file comes from a session: a browser that opens it must not run any of it.
const FILE_POLICY: HeaderValue =
    HeaderValue::from_static("sandbox; default-src 'none'; frame-ancestors 'none'");

const CROSS_ORIGIN_RESOURCE_POLICY: HeaderName =
    HeaderName::from_static("cross-origin-resource-policy");

/// The name of the cookie that holds a device's key. `__Host-` makes the browser keep it
/// for this host only, and only from HTTPS.
const COOKIE_NAME: &str = "__Host-ludwig";

/// 400 days, the most a browser keeps a cookie. Every request renews it.
const COOKIE_AGE: u32 = 400 * 24 * 60 * 60;

/// What a device that hasn't paired may load: the pairing page and what it runs.
const PAIRING_ASSETS: &[&str] = &[
    "/pair",
    "/pair.js",
    "/pairing.js",
    "/app.js",
    "/reconcile.js",
    "/view.js",
    "/failure.js",
    "/style.css",
];

/// Where the page is served.
#[derive(Debug, Clone)]
pub enum Door {
    /// `127.0.0.1:<port>`, over HTTP, without a login. Devices are paired from here, if the
    /// page is also on the network.
    Local { port: u16, network: Option<Network> },
    /// `<name>:<port>` for each of `names`, over HTTPS, for paired devices only.
    Lan { names: Vec<String>, port: u16 },
}

/// What a device needs to pair, shown only on this computer.
#[derive(Debug, Clone)]
pub struct Network {
    /// The pairing page on the network, such as `https://host.local:5840/pair`.
    pub pair_url: String,
    /// The certificate authority to install on the device, as PEM.
    pub ca_pem: String,
    /// Its SHA-256, as the device shows it.
    pub fingerprint: String,
}

/// Which door a request came through, for the page to tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Local,
    Lan,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Lan => "lan",
        }
    }
}

/// Everything the daemon serves through `door`.
pub fn router(hub: Hub, door: Door) -> Router {
    let common = Router::new()
        .route("/", get(|| asset(Path("index.html".to_owned()))))
        .route("/{name}", get(asset))
        .route("/vendor/{name}", get(vendored))
        .route("/files/{item}/{n}", get(file))
        .route("/replies", post(reply))
        .route("/answers", post(answer))
        .route("/amendments", post(amend))
        .route("/drafts", post(save_drafts))
        .route("/runs", post(answer_run))
        .route("/read", post(read))
        .route("/later", post(later))
        .route("/messages", post(message))
        .route("/start", post(start))
        .route("/stop", post(stop))
        .route("/work", post(work))
        .route("/revoke", post(revoke));
    match door {
        Door::Local { port, network } => {
            let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
            let network = Arc::new(network);
            common
                .route("/events", get(|hub| events(hub, None, Side::Local)))
                .route(
                    "/pairing",
                    post({
                        let network = network.clone();
                        move |hub| pairing(hub, network)
                    }),
                )
                .route("/ca.crt", get(move || authority(network)))
                .with_state(hub)
                .layer(middleware::from_fn_with_state(
                    Guard::new("http", hosts),
                    only_this_page,
                ))
        }
        Door::Lan { names, port } => {
            let hosts = names.iter().map(|name| format!("{name}:{port}"));
            common
                .route(
                    "/events",
                    get(|hub, Extension(device): Extension<DeviceId>| {
                        events(hub, Some(device), Side::Lan)
                    }),
                )
                .route(
                    "/pair",
                    get(|| asset(Path("pair.html".to_owned()))).post(pair),
                )
                .route("/pairing", post(only_on_this_computer))
                .route("/ca.crt", get(only_on_this_computer))
                .layer(middleware::from_fn_with_state(hub.clone(), only_paired))
                .with_state(hub)
                .layer(middleware::from_fn_with_state(
                    Guard::new("https", hosts),
                    only_this_page,
                ))
        }
    }
}

/// The hosts a door answers to, and how its own pages are reached.
#[derive(Clone)]
struct Guard {
    hosts: Arc<[String]>,
    scheme: &'static str,
}

impl Guard {
    fn new(scheme: &'static str, hosts: impl IntoIterator<Item = String>) -> Self {
        let hosts = hosts.into_iter().collect();
        Self { hosts, scheme }
    }
}

/// A site that points its own name at this computer has the wrong `Host`. A site that
/// sends a request here has the wrong `Origin`, and can't send JSON without asking first.
/// No site may put the page in a frame, where it could trick the operator into clicking.
async fn only_this_page(State(guard): State<Guard>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    // HTTP/2 has no Host, but the authority in the request's URI.
    let authority = request
        .uri()
        .authority()
        .map(|authority| authority.as_str());
    let host = text(headers, HOST).or(authority);
    let Some(host) = host.filter(|host| guard.hosts.iter().any(|h| h == host)) else {
        return failure(StatusCode::FORBIDDEN, "wrong Host");
    };
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        if text(headers, ORIGIN) != Some(&format!("{}://{host}", guard.scheme)) {
            return failure(StatusCode::FORBIDDEN, "wrong Origin");
        }
        if !is_json(headers) {
            return failure(StatusCode::FORBIDDEN, "the body must be application/json");
        }
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .entry(CONTENT_SECURITY_POLICY)
        .or_insert(PAGE_POLICY);
    response
}

/// Only a paired device gets anything but the pairing page: by the key in its cookie,
/// which every answer renews. A browser that loads a page without one is sent to pairing.
async fn only_paired(State(hub): State<Hub>, mut request: Request, next: Next) -> Response {
    // Exactly these, as they are written: no other method, and no other spelling of them.
    let path = request.uri().path();
    let pairing = match *request.method() {
        Method::GET => PAIRING_ASSETS.contains(&path),
        Method::POST => path == "/pair",
        _ => false,
    };
    if pairing {
        return next.run(request).await;
    }
    let token = cookie(request.headers());
    let Some((token, device)) = token.and_then(|t| Some((t.clone(), hub.admit_device(&t)?))) else {
        return unpaired(request.headers());
    };
    request.extensions_mut().insert(device);
    let mut response = next.run(request).await;
    if !response.headers().contains_key(SET_COOKIE) {
        response
            .headers_mut()
            .insert(SET_COOKIE, set_cookie(&token));
    }
    response
}

/// The device key in a request's cookies, if it has one that can be one.
fn cookie(headers: &HeaderMap) -> Option<Token> {
    let prefix = format!("{COOKIE_NAME}=");
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(&prefix)?.parse().ok())
}

fn set_cookie(token: &Token) -> HeaderValue {
    let cookie = format!(
        "{COOKIE_NAME}={token}; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age={COOKIE_AGE}"
    );
    HeaderValue::try_from(cookie).expect("base64url is a valid header")
}

/// Not paired: a browser that asks for a page gets one that sends it to pairing, and the
/// rest get the error as JSON, as from every other refusal.
fn unpaired(headers: &HeaderMap) -> Response {
    let wants_page = text(headers, ACCEPT).is_some_and(|accept| accept.contains("text/html"));
    if !wants_page {
        return failure(StatusCode::UNAUTHORIZED, "this device is not paired");
    }
    let html = concat!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">",
        "<meta http-equiv=\"refresh\" content=\"0; url=/pair\"><title>Ludwig</title>",
        "</head><body><p><a href=\"/pair\">Pair this device</a></p></body></html>"
    );
    let html_type = HeaderValue::from_static("text/html; charset=utf-8");
    (StatusCode::UNAUTHORIZED, [(CONTENT_TYPE, html_type)], html).into_response()
}

fn text(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

fn is_json(headers: &HeaderMap) -> bool {
    let essence = text(headers, CONTENT_TYPE).and_then(|t| t.split(';').next());
    essence.is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json"))
}

async fn asset(Path(name): Path<String>) -> Response {
    match page::asset(&name) {
        Some(asset) => ([(CONTENT_TYPE, asset.content_type)], asset.body).into_response(),
        None => failure(StatusCode::NOT_FOUND, "no such page"),
    }
}

async fn vendored(Path(name): Path<String>) -> Response {
    asset(Path(format!("vendor/{name}"))).await
}

/// The page's version first: a page that runs other code reloads before any view. Then
/// the door, and every view. A device's stream ends at the first view after it is revoked.
async fn events(State(hub): State<Hub>, device: Option<DeviceId>, side: Side) -> Response {
    let Some(views) = hub.subscribe() else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "the daemon is stopping");
    };
    let version = Event::default().event("page").data(page::VERSION);
    let door = Event::default().event("door").data(side.name());
    let paired = move |_: &Arc<View>| device.is_none_or(|device| hub.is_paired(device));
    let views = WatchStream::new(views)
        .take_while(paired)
        .map(|view| event(&view));
    let events = tokio_stream::iter([version, door])
        .chain(views)
        .map(Ok::<_, Infallible>);
    Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response()
}

fn event(view: &View) -> Event {
    let json = serde_json::to_string(view).expect("a view is plain data");
    Event::default().event("view").data(json)
}

async fn file(
    State(hub): State<Hub>,
    path: Result<Path<(MessageId, usize)>, PathRejection>,
) -> Response {
    let Ok(Path((item, n))) = path else {
        return failure(StatusCode::NOT_FOUND, "no such file");
    };
    match on_blocking_thread(move || hub.file(item, n)).await {
        Ok((kind, contents)) => (
            [
                (CONTENT_TYPE, HeaderValue::from_static(kind.content_type())),
                (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
                (CONTENT_SECURITY_POLICY, FILE_POLICY),
                (
                    CROSS_ORIGIN_RESOURCE_POLICY,
                    HeaderValue::from_static("same-origin"),
                ),
            ],
            contents,
        )
            .into_response(),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
struct ReplyRequest {
    item: MessageId,
    text: String,
}

/// The operator's answers to some parts of a question; a question in one part has only
/// the part 1.
#[derive(Deserialize)]
struct AnswersRequest {
    item: MessageId,
    parts: Vec<PartAnswer>,
}

/// A new text for the operator's answer to a part of a question to him; a question in one
/// part has only the part 1.
#[derive(Deserialize)]
struct AmendRequest {
    item: MessageId,
    part: PartNo,
    text: String,
}

/// What the operator wrote in the boxes of a question but didn't submit: it replaces what
/// was kept for it.
#[derive(Deserialize)]
struct DraftsRequest {
    item: MessageId,
    parts: Vec<PartAnswer>,
}

/// The operator's yes or no to a run that a session asked for.
#[derive(Deserialize)]
struct RunAnswerRequest {
    id: ErrandId,
    run: bool,
}

#[derive(Deserialize)]
struct ReadRequest {
    item: MessageId,
}

#[derive(Deserialize)]
struct LaterRequest {
    item: MessageId,
    later: bool,
}

#[derive(Deserialize)]
struct MessageRequest {
    to: RepoName,
    text: String,
}

#[derive(Deserialize)]
struct StartRequest {
    repo: RepoName,
    resume: bool,
}

#[derive(Deserialize)]
struct StopRequest {
    repo: RepoName,
    run: RunId,
}

#[derive(Deserialize)]
struct WorkRequest {
    repo: RepoName,
    issue: IssueNumber,
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    name: DeviceName,
}

#[derive(Deserialize)]
struct RevokeRequest {
    device: DeviceId,
}

#[derive(Serialize)]
struct PairingResponse {
    code: String,
    url: String,
    fingerprint: String,
    /// The QR code of `url`, a row a string, `1` for a dark module and `0` for a light one.
    qr: Vec<String>,
}

/// The modules of the QR code of `text`, a row a string.
fn qr_of(text: &str) -> Result<Vec<String>, qrcode::types::QrError> {
    let code = qrcode::QrCode::new(text)?;
    let dark = |color: &qrcode::Color| match color {
        qrcode::Color::Dark => '1',
        qrcode::Color::Light => '0',
    };
    let colors = code.to_colors();
    Ok(colors
        .chunks(code.width())
        .map(|row| row.iter().map(dark).collect())
        .collect())
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

const NOT_ON_THE_NETWORK: &str =
    "the page is not on the network: Ludwig's settings have no page.json";

/// A new pairing code, and where to use it.
async fn pairing(State(hub): State<Hub>, network: Arc<Option<Network>>) -> Response {
    let Some(network) = &*network else {
        return failure(StatusCode::CONFLICT, NOT_ON_THE_NETWORK);
    };
    let code = hub.pairing_code().to_string();
    let url = format!("{}#{code}", network.pair_url);
    let qr = match qr_of(&url) {
        Ok(qr) => qr,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let fingerprint = network.fingerprint.clone();
    Json(PairingResponse {
        code,
        url,
        fingerprint,
        qr,
    })
    .into_response()
}

/// The certificate authority, for the operator to install on a device.
async fn authority(network: Arc<Option<Network>>) -> Response {
    let Some(network) = &*network else {
        return failure(StatusCode::NOT_FOUND, NOT_ON_THE_NETWORK);
    };
    let headers = [
        (CONTENT_TYPE, "application/x-x509-ca-cert"),
        (
            CONTENT_DISPOSITION,
            "attachment; filename=\"ludwig-ca.crt\"",
        ),
    ];
    (headers, network.ca_pem.clone()).into_response()
}

async fn only_on_this_computer() -> Response {
    failure(
        StatusCode::FORBIDDEN,
        "only the page on Ludwig's computer does this",
    )
}

/// Spend a pairing code: the device gets its key as a cookie.
async fn pair(State(hub): State<Hub>, body: Bytes) -> Response {
    let request: PairRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(e) => return failure(StatusCode::BAD_REQUEST, e),
    };
    let paired = on_blocking_thread(move || hub.pair(&request.code, request.name)).await;
    match paired {
        Ok(token) => (StatusCode::NO_CONTENT, [(SET_COOKIE, set_cookie(&token))]).into_response(),
        Err(response) => response,
    }
}

async fn revoke(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: RevokeRequest| hub.revoke(r.device)).await
}

async fn reply(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: ReplyRequest| hub.reply(r.item, r.text)).await
}

async fn answer(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: AnswersRequest| {
        let answers = r.parts.into_iter().map(|a| (a.part, a.text));
        hub.answer(r.item, Filled::new(answers.collect())?)
    })
    .await
}

async fn amend(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: AmendRequest| {
        hub.amend(r.item, r.part, r.text)
    })
    .await
}

async fn save_drafts(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: DraftsRequest| {
        let parts = r.parts.into_iter().map(|a| (a.part, a.text));
        hub.save_drafts(r.item, parts.collect())
    })
    .await
}

async fn answer_run(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: RunAnswerRequest| hub.answer_run(r.id, r.run)).await
}

async fn read(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: ReadRequest| hub.read(r.item)).await
}

async fn later(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: LaterRequest| hub.later(r.item, r.later)).await
}

async fn message(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: MessageRequest| {
        hub.write_to(r.to, r.text).map(drop)
    })
    .await
}

async fn start(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: StartRequest| {
        let conversation = if r.resume {
            Conversation::Latest
        } else {
            Conversation::New
        };
        hub.start(&r.repo, conversation)
    })
    .await
}

async fn stop(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: StopRequest| hub.stop(&r.repo, &r.run)).await
}

async fn work(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: WorkRequest| hub.work_on(&r.repo, r.issue)).await
}

async fn record<R: DeserializeOwned + Send + 'static>(
    body: Bytes,
    act: impl FnOnce(R) -> Result<(), HubError> + Send + 'static,
) -> Response {
    let request = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(e) => return failure(StatusCode::BAD_REQUEST, e),
    };
    match on_blocking_thread(move || act(request)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => response,
    }
}

/// Run what uses the disk or another program, and turn its error into a response.
async fn on_blocking_thread<T: Send + 'static>(
    act: impl FnOnce() -> Result<T, HubError> + Send + 'static,
) -> Result<T, Response> {
    match tokio::task::spawn_blocking(act).await {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(error)) => Err(failure(status_of(&error), error)),
        Err(panic) => Err(failure(StatusCode::INTERNAL_SERVER_ERROR, panic)),
    }
}

fn status_of(error: &HubError) -> StatusCode {
    match error {
        HubError::Refused(refusal) => match refusal {
            Refusal::EmptyText
            | Refusal::NoFiles(_)
            | Refusal::BadOptions(_)
            | Refusal::BadParts(_)
            | Refusal::UnknownPart { .. }
            | Refusal::InParts(_)
            | Refusal::NotADocument(_)
            | Refusal::NotAQuestion(_)
            | Refusal::OwnMessage(_)
            | Refusal::ForARepo(_)
            | Refusal::NotFor { .. }
            | Refusal::NotFrom { .. }
            | Refusal::SameAnswer { .. }
            | Refusal::AmendsNoDocument(_)
            | Refusal::AmendsOnlyOwn(_)
            | Refusal::BadKey(_) => StatusCode::BAD_REQUEST,
            Refusal::AnotherRepo { .. }
            | Refusal::AnothersSession { .. }
            | Refusal::OperatorOnly(_)
            | Refusal::NotAParty { .. } => StatusCode::FORBIDDEN,
            Refusal::UnknownItem(_) | Refusal::UnknownMessage(_) | Refusal::UnknownFile(_) => {
                StatusCode::NOT_FOUND
            }
            Refusal::AlreadyClosed(_)
            | Refusal::PartAnswered { .. }
            | Refusal::NotAnswered { .. }
            | Refusal::UnknownAsker(_)
            | Refusal::AlreadyTaken(_)
            | Refusal::NotBlockedOn { .. }
            | Refusal::KeyUsed => StatusCode::CONFLICT,
        },
        HubError::Runner(error) => match error {
            RunnerError::NotManaged(_) => StatusCode::NOT_FOUND,
            RunnerError::RunsAlready(_)
            | RunnerError::DirectoryInUse { .. }
            | RunnerError::LeftBehind { .. }
            | RunnerError::NothingRuns(_)
            | RunnerError::AnotherRuns(_) => StatusCode::CONFLICT,
            RunnerError::Units(_) => StatusCode::INTERNAL_SERVER_ERROR,
        },
        // Only sessions say what they do, not the page.
        HubError::Doing(_) | HubError::OnIssue(_) => StatusCode::BAD_REQUEST,
        HubError::Work(error) => match error {
            WorkError::NotListed(_) | WorkError::UnknownIssue { .. } => StatusCode::NOT_FOUND,
            WorkError::NotOpen { .. } | WorkError::Handed { .. } | WorkError::CannotTell(_) => {
                StatusCode::CONFLICT
            }
        },
        HubError::Unfit(_) => StatusCode::BAD_REQUEST,
        HubError::Pair(PairError::Wrong) => StatusCode::BAD_REQUEST,
        HubError::Pair(PairError::Expired | PairError::Spent) => StatusCode::GONE,
        HubError::Device(_) => StatusCode::NOT_FOUND,
        HubError::Drafts(DraftsError::TooLarge) => StatusCode::PAYLOAD_TOO_LARGE,
        HubError::Log(_)
        | HubError::Files(_)
        | HubError::Drafts(DraftsError::Write(_) | DraftsError::Stuck(_)) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        HubError::Run(error) => match error {
            RunError::NoCommand { .. } | RunError::Unknown(_) => StatusCode::NOT_FOUND,
            RunError::NotOwnDoor | RunError::NotOf { .. } => StatusCode::FORBIDDEN,
            RunError::BadArgs(_) | RunError::Unprintable(_) => StatusCode::BAD_REQUEST,
            RunError::Going { .. }
            | RunError::NotWaiting(_)
            | RunError::Expired(_)
            | RunError::Checkout { .. }
            | RunError::Unreviewable { .. } => StatusCode::CONFLICT,
        },
    }
}

fn failure(status: StatusCode, error: impl ToString) -> Response {
    let error = error.to_string();
    (status, Json(ErrorResponse { error })).into_response()
}

#[cfg(test)]
mod tests;
