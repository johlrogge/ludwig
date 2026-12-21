use super::*;
use axum::body::{Body, BodyDataStream, to_bytes};
use axum::http::request::Builder;
use bus::{Fact, Sender};
use chrono::{DateTime, Utc};
use fact_log::{Log, LogError, MemoryLog};
use tower::ServiceExt;

const HOST_OK: &str = "127.0.0.1:5839";
const ORIGIN_OK: &str = "http://127.0.0.1:5839";

fn now() -> DateTime<Utc> {
    "2026-12-21T11:03:00Z".parse().unwrap()
}

fn sender() -> Sender {
    Sender {
        id: "session-a".parse().unwrap(),
        dir: "/projects/ludwig".into(),
    }
}

/// A hub with one open question, number 1.
fn asked() -> Hub {
    let hub = Hub::open(MemoryLog::default(), now, Utc).unwrap();
    hub.ask(&sender(), "Merge?".into()).unwrap();
    hub
}

async fn send(hub: &Hub, request: Builder, body: &str) -> Response {
    let request = request.body(Body::from(body.to_owned())).unwrap();
    router(hub.clone(), 5839).oneshot(request).await.unwrap()
}

fn get(path: &str) -> Builder {
    Request::get(path).header(HOST, HOST_OK)
}

fn post_answer() -> Builder {
    Request::post("/answers")
        .header(HOST, HOST_OK)
        .header(ORIGIN, ORIGIN_OK)
        .header(CONTENT_TYPE, "application/json")
}

async fn error_of(response: Response) -> String {
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    body["error"].as_str().unwrap().to_owned()
}

/// The next event's lines, or `None` when the stream has ended.
async fn next_event(events: &mut BodyDataStream) -> Option<String> {
    let bytes = events.next().await?.unwrap();
    Some(String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn the_page_is_served() {
    let response = send(&asked(), get("/"), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(
        response.headers()[CONTENT_SECURITY_POLICY],
        "frame-ancestors 'none'"
    );
    let response = send(&asked(), get("/main.js"), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(&asked(), get("/nothing.js"), "").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_change_is_an_event_until_the_hub_closes() {
    let hub = asked();
    let response = send(&hub, get("/events"), "").await;
    assert_eq!(response.headers()[CONTENT_TYPE], "text/event-stream");
    let mut events = response.into_body().into_data_stream();

    let expected = |hub: &Hub| {
        let view = serde_json::to_string(&**hub.subscribe().unwrap().borrow()).unwrap();
        format!("event: view\ndata: {view}\n\n")
    };
    assert_eq!(next_event(&mut events).await, Some(expected(&hub)));
    hub.answer("1".parse().unwrap(), "Yes".into()).unwrap();
    let event = next_event(&mut events).await;
    assert!(event.as_ref().unwrap().contains(r#""answer":"Yes""#));
    assert_eq!(event, Some(expected(&hub)));

    hub.close();
    assert_eq!(next_event(&mut events).await, None);
}

#[tokio::test]
async fn an_answer_is_recorded() {
    for (host, content_type) in [
        (HOST_OK, "application/json"),
        ("localhost:5839", "application/json; charset=utf-8"),
    ] {
        let hub = asked();
        let request = Request::post("/answers")
            .header(HOST, host)
            .header(ORIGIN, format!("http://{host}"))
            .header(CONTENT_TYPE, content_type);
        let response = send(&hub, request, r#"{"question":1,"text":"Yes"}"#).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(hub.answer_to("1".parse().unwrap()), Ok(Some("Yes".into())));
    }
}

#[tokio::test]
async fn a_refused_answer_says_why() {
    let hub = asked();
    let first = send(&hub, post_answer(), r#"{"question":1,"text":"Yes"}"#).await;
    assert_eq!(first.status(), StatusCode::NO_CONTENT);
    for (body, status, error) in [
        (r#"{"question":1,"text":""}"#, 400, "the text is empty"),
        (
            r#"{"question":1,"text":"No"}"#,
            409,
            "question 1 is already answered",
        ),
        (
            r#"{"question":9,"text":"No"}"#,
            404,
            "there is no question 9",
        ),
    ] {
        let response = send(&hub, post_answer(), body).await;
        assert_eq!(response.status(), status);
        assert_eq!(error_of(response).await, error);
    }
    let response = send(&hub, post_answer(), "nonsense").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_failed_write_is_an_error() {
    struct FullLog(MemoryLog);
    impl Log for FullLog {
        fn read(&self) -> Result<Vec<Fact>, LogError> {
            self.0.read()
        }
        fn append(&mut self, _: &[Fact]) -> Result<(), LogError> {
            Err(LogError::Broken)
        }
    }
    let log = MemoryLog::default();
    let hub = Hub::open(log.clone(), now, Utc).unwrap();
    hub.ask(&sender(), "Merge?".into()).unwrap();
    let hub = Hub::open(FullLog(log), now, Utc).unwrap();
    let response = send(&hub, post_answer(), r#"{"question":1,"text":"Yes"}"#).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(hub.answer_to("1".parse().unwrap()), Ok(None));
}

#[tokio::test]
async fn other_sites_are_kept_out() {
    let hub = asked();
    let answer = |host: Option<&str>, origin: Option<&str>, content_type: Option<&str>| {
        [(HOST, host), (ORIGIN, origin), (CONTENT_TYPE, content_type)]
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?.to_owned())))
            .fold(Request::post("/answers"), |r, (name, value)| {
                r.header(name, value)
            })
    };
    let json = Some("application/json");
    let requests = [
        Request::get("/"),
        Request::get("/").header(HOST, "evil.example:5839"),
        Request::get("/events").header(HOST, "127.0.0.1:80"),
        Request::get("/unknown/path").header(HOST, "evil.example:5839"),
        answer(Some("evil.example:5839"), Some(ORIGIN_OK), json),
        answer(Some(HOST_OK), Some("http://evil.example"), json),
        answer(Some(HOST_OK), Some("http://localhost:5839"), json),
        answer(Some(HOST_OK), Some("null"), json),
        answer(Some(HOST_OK), None, json),
        answer(Some(HOST_OK), Some(ORIGIN_OK), Some("text/plain")),
        answer(Some(HOST_OK), Some(ORIGIN_OK), None),
    ];
    for request in requests {
        let shown = format!("{request:?}");
        let response = send(&hub, request, r#"{"question":1,"text":"Yes"}"#).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{shown}");
    }
    assert_eq!(hub.answer_to("1".parse().unwrap()), Ok(None));
}
