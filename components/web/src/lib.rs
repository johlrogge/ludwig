//! The daemon's HTTP side. The contract with the page is
//! `components/page/web/src/api.ts`.
//!
//! The daemon has no login. What keeps other web sites open in the same browser out is
//! [`only_this_page`].

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Request, State};
use axum::http::header::{
    CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, HeaderName, HeaderValue, ORIGIN,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bus::{MessageId, Refusal, RepoName};
use hub::{Hub, HubError, View, WorkError};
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

/// Everything the daemon serves on `127.0.0.1:<port>`.
pub fn router(hub: Hub, port: u16) -> Router {
    let hosts: Arc<[String]> = [format!("127.0.0.1:{port}"), format!("localhost:{port}")].into();
    Router::new()
        .route("/", get(|| asset(Path("index.html".to_owned()))))
        .route("/{name}", get(asset))
        .route("/vendor/{name}", get(vendored))
        .route("/events", get(events))
        .route("/files/{item}/{n}", get(file))
        .route("/replies", post(reply))
        .route("/read", post(read))
        .route("/later", post(later))
        .route("/messages", post(message))
        .route("/start", post(start))
        .route("/stop", post(stop))
        .route("/work", post(work))
        .with_state(hub)
        .layer(middleware::from_fn_with_state(hosts, only_this_page))
}

/// A site that points its own name at 127.0.0.1 has the wrong `Host`. A site that sends
/// a request here has the wrong `Origin`, and can't send JSON without asking first. No
/// site may put the page in a frame, where it could trick the operator into clicking.
async fn only_this_page(
    State(hosts): State<Arc<[String]>>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers();
    let Some(host) = text(headers, HOST).filter(|host| hosts.iter().any(|h| h == host)) else {
        return failure(StatusCode::FORBIDDEN, "wrong Host");
    };
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        if text(headers, ORIGIN) != Some(&format!("http://{host}")) {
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

async fn events(State(hub): State<Hub>) -> Response {
    let Some(views) = hub.subscribe() else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "the daemon is stopping");
    };
    // The page's version first: a page that runs other code reloads before any view.
    let version = Event::default().event("page").data(page::VERSION);
    let views = WatchStream::new(views).map(|view| event(&view));
    let events = tokio_stream::once(version)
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

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

async fn reply(State(hub): State<Hub>, body: Bytes) -> Response {
    record(body, move |r: ReplyRequest| hub.reply(r.item, r.text)).await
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
            | Refusal::NotADocument(_)
            | Refusal::NotAQuestion(_)
            | Refusal::OwnMessage(_)
            | Refusal::ForARepo(_)
            | Refusal::NotFor { .. }
            | Refusal::NotFrom { .. } => StatusCode::BAD_REQUEST,
            Refusal::AnotherRepo { .. }
            | Refusal::AnothersSession { .. }
            | Refusal::OperatorOnly(_)
            | Refusal::NotAParty { .. } => StatusCode::FORBIDDEN,
            Refusal::UnknownItem(_) | Refusal::UnknownMessage(_) | Refusal::UnknownFile(_) => {
                StatusCode::NOT_FOUND
            }
            Refusal::AlreadyClosed(_) | Refusal::AlreadyTaken(_) | Refusal::NotBlockedOn { .. } => {
                StatusCode::CONFLICT
            }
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
        HubError::Doing(_) => StatusCode::BAD_REQUEST,
        HubError::Work(error) => match error {
            WorkError::NotListed(_) | WorkError::UnknownIssue { .. } => StatusCode::NOT_FOUND,
            WorkError::NotOpen { .. } | WorkError::Handed { .. } | WorkError::CannotTell(_) => {
                StatusCode::CONFLICT
            }
        },
        HubError::Unfit(_) => StatusCode::BAD_REQUEST,
        HubError::Log(_) | HubError::Files(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn failure(status: StatusCode, error: impl ToString) -> Response {
    let error = error.to_string();
    (status, Json(ErrorResponse { error })).into_response()
}

#[cfg(test)]
mod tests;
