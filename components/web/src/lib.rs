//! The daemon's HTTP side. The contract with the page is
//! `components/page/web/src/api.ts`.
//!
//! The daemon has no login. What keeps other web sites open in the same browser out is
//! [`only_this_page`].

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::header::{
    CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, HeaderName, HeaderValue, ORIGIN,
};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bus::view::View;
use bus::{MessageId, Refusal};
use hub::{Hub, HubError};
use serde::{Deserialize, Serialize};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::WatchStream;

/// Everything the daemon serves on `127.0.0.1:<port>`.
pub fn router(hub: Hub, port: u16) -> Router {
    let hosts: Arc<[String]> = [format!("127.0.0.1:{port}"), format!("localhost:{port}")].into();
    Router::new()
        .route("/", get(|| asset(Path("index.html".to_owned()))))
        .route("/{name}", get(asset))
        .route("/events", get(events))
        .route("/answers", post(answer))
        .with_state(hub)
        .layer(middleware::from_fn_with_state(hosts, only_this_page))
}

/// A site that points its own name at 127.0.0.1 has the wrong `Host`. A site that sends
/// a request here has the wrong `Origin`, and can't send JSON without asking first. No
/// site may put the page in a frame, where it could trick Joakim into clicking.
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
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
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

async fn events(State(hub): State<Hub>) -> Response {
    let Some(views) = hub.subscribe() else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "the daemon is stopping");
    };
    let events = WatchStream::new(views).map(|view| Ok::<_, Infallible>(event(&view)));
    Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response()
}

fn event(view: &View) -> Event {
    let json = serde_json::to_string(view).expect("a view is plain data");
    Event::default().event("view").data(json)
}

#[derive(Deserialize)]
struct AnswerRequest {
    question: MessageId,
    text: String,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

async fn answer(State(hub): State<Hub>, body: Bytes) -> Response {
    let AnswerRequest { question, text } = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(e) => return failure(StatusCode::BAD_REQUEST, e),
    };
    let recorded = tokio::task::spawn_blocking(move || hub.answer(question, text)).await;
    match recorded {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(error)) => failure(status_of(&error), error),
        Err(panic) => failure(StatusCode::INTERNAL_SERVER_ERROR, panic),
    }
}

fn status_of(error: &HubError) -> StatusCode {
    match error {
        HubError::Refused(Refusal::EmptyText) => StatusCode::BAD_REQUEST,
        HubError::Refused(Refusal::UnknownQuestion(_)) => StatusCode::NOT_FOUND,
        HubError::Refused(Refusal::AlreadyAnswered(_)) => StatusCode::CONFLICT,
        HubError::Log(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn failure(status: StatusCode, error: impl ToString) -> Response {
    let error = error.to_string();
    (status, Json(ErrorResponse { error })).into_response()
}

#[cfg(test)]
mod tests;
