use super::*;
use attachment::{ContentHash, File};
use axum::body::{Body, BodyDataStream, to_bytes};
use axum::http::request::Builder;
use bus::{Answer, Ask, Bus, Fact, Sender, Speaker};
use chrono::{DateTime, Utc};
use fact_log::{Log, LogError, MemoryLog};
use file_store::{FileStore, MemoryStorage, Storage};
use issue::MemoryFiles;
use repos::{Bytes, Repo};
use runner::{MemoryUnits, Run, Runner, UnitsError};
use sessions::{MemorySessions, Watch};
use tower::ServiceExt;

const HOST_OK: &str = "127.0.0.1:5839";
const ORIGIN_OK: &str = "http://127.0.0.1:5839";

fn now() -> DateTime<Utc> {
    "2026-12-21T11:03:00Z".parse().unwrap()
}

fn sender() -> Speaker {
    session_of("ludwig")
}

fn session_of(repo: &str) -> Speaker {
    let claim = Sender {
        id: format!("session of {repo}").parse().unwrap(),
        dir: format!("/projects/{repo}"),
        repo: repo.parse().unwrap(),
    };
    bus::Door::Shared.admit(claim, &Bus::default()).unwrap()
}

fn no_sessions() -> Watch {
    Watch::new(MemorySessions::default(), |_| Ok(None))
}

fn open(log: impl Log + 'static, files: MemoryStorage) -> Hub {
    let runner = Runner::new(Vec::new(), MemoryUnits::new(now));
    Hub::open(
        log,
        FileStore::new(files),
        now,
        Utc,
        runner,
        no_sessions(),
        MemoryFiles::default(),
        goals::MemoryFiles::default(),
        hub::Stores::in_memory(),
        vec![],
    )
    .unwrap()
}

/// A hub that manages utsikt, and its units.
fn managing() -> (Hub, MemoryUnits) {
    let repo = Repo {
        name: "utsikt".parse().unwrap(),
        dir: "/projects/utsikt".into(),
        read: vec![],
        memory: Bytes::gb(8),
        ssh: vec![],
        color: None,
        commands: Default::default(),
    };
    let units = MemoryUnits::new(now);
    let runner = Runner::new(vec![repo], units.clone());
    let files = FileStore::new(MemoryStorage::default());
    let hub = Hub::open(
        MemoryLog::default(),
        files,
        now,
        Utc,
        runner,
        no_sessions(),
        MemoryFiles::default(),
        goals::MemoryFiles::default(),
        hub::Stores::in_memory(),
        vec![],
    );
    (hub.unwrap(), units)
}

/// A hub with one open question, number 1.
fn asked() -> Hub {
    let hub = open(MemoryLog::default(), MemoryStorage::default());
    hub.ask(&sender(), Ask::new(None, "Merge?"), vec![])
        .unwrap();
    hub
}

/// A hub with an open question, number 1, and an open document, number 2, with a page
/// and a picture.
fn shown(files: MemoryStorage) -> Hub {
    let hub = open(MemoryLog::default(), files);
    hub.ask(&sender(), Ask::new(None, "Merge?"), vec![])
        .unwrap();
    let files = [("a.html", HTML), ("b.png", PNG)].map(|(name, contents)| File {
        name: name.into(),
        contents: contents.into(),
    });
    hub.show(&sender(), String::new(), files.into(), None)
        .unwrap();
    hub
}

const HTML: &[u8] = b"<script>alert(1)</script>";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\xff";

fn answer_to(hub: &Hub, item: &str) -> Answer {
    hub.answer_to(&sender(), item.parse().unwrap()).unwrap()
}

async fn send(hub: &Hub, request: Builder, body: &str) -> Response {
    let request = request.body(Body::from(body.to_owned())).unwrap();
    let door = Door::Local {
        port: 5839,
        network: None,
    };
    router(hub.clone(), door).oneshot(request).await.unwrap()
}

fn get(path: &str) -> Builder {
    Request::get(path).header(HOST, HOST_OK)
}

fn post(path: &str) -> Builder {
    Request::post(path)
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
    let response = send(&asked(), get("/vendor/marked.esm.js"), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    for missing in ["/nothing.js", "/vendor/nothing.js", "/vendor/README.md"] {
        let response = send(&asked(), get(missing), "").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{missing}");
    }
}

#[tokio::test]
async fn the_page_version_comes_first_then_every_change_until_the_hub_closes() {
    let hub = asked();
    let response = send(&hub, get("/events"), "").await;
    assert_eq!(response.headers()[CONTENT_TYPE], "text/event-stream");
    let mut events = response.into_body().into_data_stream();

    let expected = |hub: &Hub| {
        let view = serde_json::to_string(&**hub.subscribe().unwrap().borrow()).unwrap();
        format!("event: view\ndata: {view}\n\n")
    };
    let version = format!("event: page\ndata: {}\n\n", page::VERSION);
    assert_eq!(next_event(&mut events).await, Some(version));
    let door = "event: door\ndata: local\n\n".to_owned();
    assert_eq!(next_event(&mut events).await, Some(door));
    assert_eq!(next_event(&mut events).await, Some(expected(&hub)));
    hub.reply("1".parse().unwrap(), "Yes".into()).unwrap();
    let event = next_event(&mut events).await;
    assert!(event.as_ref().unwrap().contains(r#""answer":"Yes""#));
    assert_eq!(event, Some(expected(&hub)));

    hub.close();
    assert_eq!(next_event(&mut events).await, None);
}

#[tokio::test]
async fn a_reply_is_recorded() {
    for (host, content_type) in [
        (HOST_OK, "application/json"),
        ("localhost:5839", "application/json; charset=utf-8"),
    ] {
        let hub = asked();
        let request = Request::post("/replies")
            .header(HOST, host)
            .header(ORIGIN, format!("http://{host}"))
            .header(CONTENT_TYPE, content_type);
        let response = send(&hub, request, r#"{"item":1,"text":"Yes"}"#).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            answer_to(&hub, "1"),
            Answer::Closed {
                reply: Some("Yes".into()),
                amended: false,
            }
        );
    }
}

/// A hub with a question in two parts, number 1, and a question in one, number 2.
fn asked_in_parts() -> Hub {
    let hub = open(MemoryLog::default(), MemoryStorage::default());
    let parts = vec![
        ("Who?".into(), vec![]),
        ("Port?".into(), vec!["8080".into()]),
    ];
    let ask = Ask {
        parts: bus::Parts::new(vec![], parts).unwrap(),
        ..Ask::new(None, "Vision")
    };
    hub.ask(&sender(), ask, vec![]).unwrap();
    hub.ask(&sender(), Ask::new(None, "Merge?"), vec![])
        .unwrap();
    hub
}

#[tokio::test]
async fn answers_are_recorded_part_by_part() {
    let hub = asked_in_parts();
    let body = r#"{"item":1,"parts":[{"part":2,"text":"8080"}]}"#;
    let response = send(&hub, post("/answers"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let Answer::Parts { given, open, .. } = answer_to(&hub, "1") else {
        panic!("{:?}", answer_to(&hub, "1"));
    };
    assert_eq!((given.len(), open.len()), (1, 1));
    let body = r#"{"item":1,"parts":[{"part":1,"text":"Joakim"}]}"#;
    let response = send(&hub, post("/answers"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let Answer::Parts { given, open, .. } = answer_to(&hub, "1") else {
        panic!("{:?}", answer_to(&hub, "1"));
    };
    assert_eq!((given.len(), open.len()), (2, 0));

    let body = r#"{"item":2,"parts":[{"part":1,"text":"Yes"}]}"#;
    let response = send(&hub, post("/answers"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let yes = Answer::Closed {
        reply: Some("Yes".into()),
        amended: false,
    };
    assert_eq!(answer_to(&hub, "2"), yes);
}

#[tokio::test]
async fn an_answer_to_parts_is_refused_with_its_reason() {
    let hub = asked_in_parts();
    let body = r#"{"item":1,"parts":[{"part":1,"text":"Me"}]}"#;
    let response = send(&hub, post("/answers"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = send(
        &hub,
        post("/answers"),
        r#"{"item":2,"parts":[{"part":1,"text":"Yes"}]}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    for (body, status, error) in [
        (r#"{"item":1,"parts":[]}"#, 400, "no part is answered"),
        (
            r#"{"item":1,"parts":[{"part":2,"text":" "}]}"#,
            400,
            "the text is empty",
        ),
        (
            r#"{"item":1,"parts":[{"part":3,"text":"x"}]}"#,
            400,
            "1 has no part 3",
        ),
        (
            r#"{"item":1,"parts":[{"part":1,"text":"x"}]}"#,
            409,
            "part 1 of 1 is already answered",
        ),
        (
            r#"{"item":2,"parts":[{"part":1,"text":"x"}]}"#,
            409,
            "2 is already closed",
        ),
        (
            r#"{"item":9,"parts":[{"part":1,"text":"x"}]}"#,
            404,
            "there is no question or document 9",
        ),
    ] {
        let response = send(&hub, post("/answers"), body).await;
        assert_eq!(response.status(), status, "{body}");
        assert_eq!(error_of(response).await, error);
    }
    let long = format!(r#"{{"item":2,"text":"{}"}}"#, "a".repeat(1001));
    let response = send(&asked_in_parts(), post("/replies"), &long).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        error_of(response).await,
        "the answer to part 1 is longer than 1000 characters"
    );
    let response = send(&hub, post("/replies"), r#"{"item":1,"text":"Me"}"#).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        error_of(response).await,
        "1 is a question in parts: answer each part in its own box"
    );
    let response = send(&hub, post("/answers"), "nonsense").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_answer_is_amended_and_its_repo_told() {
    let hub = asked_in_parts();
    for (path, body) in [
        ("/answers", r#"{"item":1,"parts":[{"part":1,"text":"Me"}]}"#),
        ("/replies", r#"{"item":2,"text":"Yes"}"#),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{path}");
    }
    let body = r#"{"item":1,"part":1,"text":"Joakim"}"#;
    let response = send(&hub, post("/amendments"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let Answer::Parts { given, .. } = answer_to(&hub, "1") else {
        panic!("{:?}", answer_to(&hub, "1"));
    };
    assert_eq!(
        (given[0].answer.as_str(), given[0].amended),
        ("Joakim", true)
    );
    let body = r#"{"item":2,"part":1,"text":"No"}"#;
    let response = send(&hub, post("/amendments"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let no = Answer::Closed {
        reply: Some("No".into()),
        amended: true,
    };
    assert_eq!(answer_to(&hub, "2"), no);
    // Each is taken, or the next poll hands the same one again.
    let told: Vec<_> = std::iter::from_fn(|| {
        let message = hub.next_message(&sender())?;
        hub.take(&sender(), message.id).unwrap();
        Some(message)
    })
    .take(3)
    .collect();
    let told: Vec<_> = told
        .iter()
        .map(|m| (m.id.to_string(), m.from.clone()))
        .collect();
    let from_operator = |id: &str| (id.to_owned(), None);
    assert_eq!(told, [from_operator("3"), from_operator("4")]);

    let to_utsikt = Ask::new(Some("utsikt".parse().unwrap()), "Port?");
    hub.ask(&sender(), to_utsikt, vec![]).unwrap();
    let long = format!(r#"{{"item":2,"part":1,"text":"{}"}}"#, "a".repeat(1001));
    for (body, status, error) in [
        (
            r#"{"item":1,"part":2,"text":"80"}"#,
            409,
            "part 2 of 1 has no answer yet, so there is none to amend",
        ),
        (
            r#"{"item":1,"part":1,"text":"Joakim"}"#,
            400,
            "the answer to part 1 of 1 is that text already",
        ),
        (
            r#"{"item":1,"part":1,"text":" "}"#,
            400,
            "the text is empty",
        ),
        (r#"{"item":1,"part":3,"text":"x"}"#, 400, "1 has no part 3"),
        (
            &long,
            400,
            "the answer to part 1 is longer than 1000 characters",
        ),
        (
            r#"{"item":5,"part":1,"text":"x"}"#,
            400,
            "5 is between repos, or to one: only the answers to questions to the operator can be amended",
        ),
        (
            r#"{"item":9,"part":1,"text":"x"}"#,
            404,
            "there is no question or document 9",
        ),
    ] {
        let response = send(&hub, post("/amendments"), body).await;
        assert_eq!(response.status(), status, "{body}");
        assert_eq!(error_of(response).await, error);
    }
    let elsewhere = Request::post("/amendments")
        .header(HOST, HOST_OK)
        .header(ORIGIN, "http://evil.example")
        .header(CONTENT_TYPE, "application/json");
    let body = r#"{"item":2,"part":1,"text":"Maybe"}"#;
    let response = send(&hub, elsewhere, body).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn drafts_are_kept_for_the_parts_not_answered() {
    let hub = asked_in_parts();
    let body = r#"{"item":1,"parts":[{"part":1,"text":"Joa"},{"part":2,"text":""}]}"#;
    let response = send(&hub, post("/drafts"), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let shown = hub.subscribe().unwrap().borrow().clone();
    let drafts: Vec<_> = shown.bus.waiting[0]
        .parts
        .iter()
        .map(|p| p.draft.clone())
        .collect();
    assert_eq!(drafts, [Some("Joa".to_owned()), None]);

    let answered = r#"{"item":1,"parts":[{"part":2,"text":"8080"}]}"#;
    send(&hub, post("/answers"), answered).await;
    for (body, status, error) in [
        (
            r#"{"item":1,"parts":[{"part":2,"text":"x"}]}"#,
            409,
            "part 2 of 1 is already answered",
        ),
        (
            r#"{"item":1,"parts":[{"part":5,"text":"x"}]}"#,
            400,
            "1 has no part 5",
        ),
        (
            r#"{"item":9,"parts":[]}"#,
            404,
            "there is no question or document 9",
        ),
    ] {
        let response = send(&hub, post("/drafts"), body).await;
        assert_eq!(response.status(), status, "{body}");
        assert_eq!(error_of(response).await, error);
    }
}

/// A hub where mdma may run `ci`, which waits for the operator, on a clock that the test
/// moves, and mdma's session through its own door.
fn running() -> (
    Hub,
    Speaker,
    std::sync::Arc<std::sync::Mutex<DateTime<Utc>>>,
) {
    use std::sync::{Arc, Mutex};
    let clock = Arc::new(Mutex::new(now()));
    let read = clock.clone();
    let at = move || *read.lock().unwrap();
    let name: RepoName = "mdma".parse().unwrap();
    let secret: secrets::SecretId = "key-1".parse().unwrap();
    let limit = std::time::Duration::from_secs(60);
    let args = vec![repos::Arg::Fixed("status".into())];
    let env = "GH_TOKEN".parse().unwrap();
    let ci = repos::Command::for_tests("/usr/bin/gh", args, secret.clone(), env, false, limit);
    let repo = Repo {
        name: name.clone(),
        dir: "/projects/mdma".into(),
        read: vec![],
        memory: Bytes::gb(8),
        ssh: vec![],
        color: None,
        commands: [("ci".parse().unwrap(), ci)].into(),
    };
    let secrets = secrets::MemorySecrets::default().with(&name, &secret, b"s3cr3t");
    let errands = errand::MemoryErrands::default().then(Ok((0, b"green".to_vec())));
    let hub = Hub::open(
        MemoryLog::default(),
        FileStore::new(MemoryStorage::default()),
        at.clone(),
        Utc,
        Runner::new(vec![repo], MemoryUnits::new(at)),
        no_sessions(),
        MemoryFiles::default(),
        goals::MemoryFiles::default(),
        hub::Stores::in_memory(),
        vec![],
    )
    .unwrap()
    .with_errands(errands, secrets, |job| job());
    let claim = Sender {
        id: "session of mdma".parse().unwrap(),
        dir: "/projects/mdma".into(),
        repo: name.clone(),
    };
    let session = bus::Door::Of(name).admit(claim, &Bus::default()).unwrap();
    (hub, session, clock)
}

#[tokio::test]
async fn the_operator_answers_a_run_once_and_in_time() {
    let (hub, session, clock) = running();
    let id = hub.run(&session, "ci", vec![]).unwrap();
    let runs = || hub.subscribe().unwrap().borrow().runs.len();
    assert_eq!(runs(), 1);
    let yes = r#"{"id":1,"run":true}"#;
    let response = send(&hub, post("/runs"), yes).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(runs(), 0);
    let done = bus::RunResult::Done {
        exit: 0,
        output: b"green".to_vec(),
        truncated: false,
    };
    assert_eq!(hub.run_result(&session, id).unwrap(), done);
    let again = send(&hub, post("/runs"), r#"{"id":1,"run":false}"#).await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
    assert_eq!(error_of(again).await, "run 1 doesn't wait for an answer");

    let late = hub.run(&session, "ci", vec![]).unwrap();
    *clock.lock().unwrap() += chrono::TimeDelta::minutes(30);
    let response = send(&hub, post("/runs"), r#"{"id":2,"run":true}"#).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(error_of(response).await.contains("expired"));
    let expired = "the operator did not answer within 30 minutes, so it did not run";
    let failed = bus::RunResult::Failed(expired.into());
    assert_eq!(hub.run_result(&session, late).unwrap(), failed);

    let unknown = send(&hub, post("/runs"), r#"{"id":9,"run":true}"#).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let bad = send(&hub, post("/runs"), r#"{"id":2,"run":"yes"}"#).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_document_is_put_off_taken_back_and_read() {
    let hub = shown(MemoryStorage::default());
    for (path, body, answer) in [
        (
            "/later",
            r#"{"item":2,"later":true}"#,
            Answer::Open { later: true },
        ),
        (
            "/later",
            r#"{"item":2,"later":true}"#,
            Answer::Open { later: true },
        ),
        (
            "/later",
            r#"{"item":2,"later":false}"#,
            Answer::Open { later: false },
        ),
        (
            "/read",
            r#"{"item":2}"#,
            Answer::Closed {
                reply: None,
                amended: false,
            },
        ),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{path} {body}");
        assert_eq!(answer_to(&hub, "2"), answer);
    }
}

#[tokio::test]
async fn a_refusal_says_why() {
    let hub = shown(MemoryStorage::default());
    let first = send(&hub, post("/read"), r#"{"item":2}"#).await;
    assert_eq!(first.status(), StatusCode::NO_CONTENT);
    let unknown = "there is no question or document 9";
    for (path, body, status, error) in [
        (
            "/replies",
            r#"{"item":1,"text":""}"#,
            400,
            "the text is empty",
        ),
        (
            "/replies",
            r#"{"item":2,"text":"No"}"#,
            409,
            "2 is already closed",
        ),
        ("/replies", r#"{"item":9,"text":"No"}"#, 404, unknown),
        (
            "/read",
            r#"{"item":1}"#,
            400,
            "1 is a question: only a reply closes it",
        ),
        ("/read", r#"{"item":2}"#, 409, "2 is already closed"),
        ("/read", r#"{"item":9}"#, 404, unknown),
        (
            "/later",
            r#"{"item":2,"later":true}"#,
            409,
            "2 is already closed",
        ),
        ("/later", r#"{"item":9,"later":true}"#, 404, unknown),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), status, "{path} {body}");
        assert_eq!(error_of(response).await, error);
    }
    for path in ["/replies", "/read", "/later"] {
        let response = send(&hub, post(path), "nonsense").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(!error_of(response).await.is_empty());
    }
}

#[tokio::test]
async fn the_operator_writes_to_a_repo() {
    let hub = asked();
    let response = send(&hub, post("/messages"), r#"{"to":"utsikt","text":"Hi"}"#).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let message = hub.next_message(&session_of("utsikt")).unwrap();
    hub.take(&session_of("utsikt"), message.id).unwrap();
    assert_eq!((message.from, message.text.as_str()), (None, "Hi"));

    let own = "2 is the operator's own message: only the repo that gets it can reply";
    let bad_name = "a repo's name must not be blank";
    for (path, body, error) in [
        (
            "/messages",
            r#"{"to":"utsikt","text":" "}"#,
            "the text is empty",
        ),
        ("/messages", r#"{"to":" ","text":"Hi"}"#, bad_name),
        ("/messages", r#"{"to":"a/b","text":"Hi"}"#, bad_name),
        ("/messages", r#"{"text":"Hi"}"#, "missing field `to`"),
        ("/replies", r#"{"item":2,"text":"Hi"}"#, own),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path} {body}");
        let why = error_of(response).await;
        assert!(why.starts_with(error), "{why}");
    }
    assert!(hub.next_message(&session_of("utsikt")).is_none());
}

#[tokio::test]
async fn the_operator_answers_a_repos_question_once() {
    let hub = asked();
    let to = Some("utsikt".parse().unwrap());
    hub.ask(&sender(), Ask::new(to, "Which port?"), vec![])
        .unwrap();
    for status in [StatusCode::NO_CONTENT, StatusCode::CONFLICT] {
        let response = send(&hub, post("/replies"), r#"{"item":2,"text":"80"}"#).await;
        assert_eq!(response.status(), status);
    }
    for (path, body) in [
        ("/read", r#"{"item":2}"#),
        ("/later", r#"{"item":2,"later":true}"#),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    assert_eq!(
        answer_to(&hub, "2"),
        Answer::Closed {
            reply: Some("80".into()),
            amended: false,
        }
    );
}

#[tokio::test]
async fn a_file_is_served_so_that_nothing_in_it_runs() {
    let hub = shown(MemoryStorage::default());
    for (path, content_type, contents) in [
        ("/files/2/0", "text/plain; charset=utf-8", HTML),
        ("/files/2/1", "image/png", PNG),
    ] {
        let response = send(&hub, get(path), "").await;
        assert_eq!(response.status(), StatusCode::OK);
        for (header, value) in [
            ("content-type", content_type),
            ("x-content-type-options", "nosniff"),
            (
                "content-security-policy",
                "sandbox; default-src 'none'; frame-ancestors 'none'",
            ),
            ("cross-origin-resource-policy", "same-origin"),
        ] {
            let values: Vec<_> = response.headers().get_all(header).iter().collect();
            assert_eq!(values, [value], "{header}");
        }
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body, contents);
    }
    for path in [
        "/files/2/2",
        "/files/1/0",
        "/files/9/0",
        "/files/2/-1",
        "/files/x/0",
    ] {
        let response = send(&hub, get(path), "").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert!(!error_of(response).await.is_empty());
    }
}

#[tokio::test]
async fn a_damaged_or_missing_file_is_an_error() {
    let files = MemoryStorage::default();
    let log = MemoryLog::default();
    let hub = open(log.clone(), files.clone());
    let file = File {
        name: "a.md".into(),
        contents: b"right".into(),
    };
    hub.show(&sender(), String::new(), vec![file], None)
        .unwrap();
    files.write(&ContentHash::of(b"right"), b"wrong").unwrap();

    let without_files = open(log, MemoryStorage::default());
    for (hub, why) in [(hub, "damaged"), (without_files, "missing")] {
        let response = send(&hub, get("/files/1/0"), "").await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let error = error_of(response).await;
        assert!(error.contains(why), "{error}");
    }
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
    let hub = open(log.clone(), MemoryStorage::default());
    hub.ask(&sender(), Ask::new(None, "Merge?"), vec![])
        .unwrap();
    let hub = open(FullLog(log), MemoryStorage::default());
    let response = send(&hub, post("/replies"), r#"{"item":1,"text":"Yes"}"#).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(answer_to(&hub, "1"), Answer::Open { later: false });
}

#[tokio::test]
async fn sessions_are_started_and_stopped() {
    let (hub, units) = managing();
    let runs = "a session of utsikt runs already";
    let ended = "nothing runs for utsikt";
    let another = "that session of utsikt has ended; the one that runs now is another";
    let unmanaged = "mdma is not on the list of repos that Ludwig starts sessions for";
    for (path, body, status, error) in [
        ("/stop", r#"{"repo":"utsikt","run":"run-1"}"#, 409, ended),
        ("/start", r#"{"repo":"utsikt","resume":false}"#, 204, ""),
        ("/start", r#"{"repo":"utsikt","resume":true}"#, 409, runs),
        ("/stop", r#"{"repo":"utsikt","run":"run-1"}"#, 204, ""),
        ("/start", r#"{"repo":"utsikt","resume":true}"#, 204, ""),
        ("/stop", r#"{"repo":"utsikt","run":"run-1"}"#, 409, another),
        ("/stop", r#"{"repo":"utsikt","run":"run-2"}"#, 204, ""),
        (
            "/start",
            r#"{"repo":"mdma","resume":false}"#,
            404,
            unmanaged,
        ),
        ("/stop", r#"{"repo":"mdma","run":"run-1"}"#, 404, unmanaged),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), status, "{path} {body}");
        if status != 204 {
            assert_eq!(error_of(response).await, error);
        }
    }
    let conversations: Vec<_> = units.started().into_iter().map(|(_, c)| c).collect();
    assert_eq!(conversations, [Conversation::New, Conversation::Latest]);

    for (path, body) in [
        ("/start", "nonsense"),
        ("/start", r#"{"repo":"utsikt"}"#),
        ("/start", r#"{"repo":"../utsikt","resume":false}"#),
        ("/stop", r#"{"repo":"utsikt"}"#),
    ] {
        let response = send(&hub, post(path), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path} {body}");
    }

    units.becomes(&"utsikt".parse().unwrap(), Run::LeftBehind { processes: 1 });
    let left = "an earlier session of utsikt left 1 process behind";
    let response = send(&hub, post("/start"), r#"{"repo":"utsikt","resume":false}"#).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(error_of(response).await, left);

    units.fail(Some(UnitsError("no systemd".into())));
    let response = send(&hub, post("/start"), r#"{"repo":"utsikt","resume":false}"#).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error_of(response).await, "no systemd");
    assert_eq!(units.started().len(), 2);
}

#[tokio::test]
async fn other_sites_are_kept_out() {
    let hub = asked();
    let write = Request::post("/messages")
        .header(HOST, HOST_OK)
        .header(CONTENT_TYPE, "application/json");
    let answer = |host: Option<&str>, origin: Option<&str>, content_type: Option<&str>| {
        [(HOST, host), (ORIGIN, origin), (CONTENT_TYPE, content_type)]
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?.to_owned())))
            .fold(Request::post("/replies"), |r, (name, value)| {
                r.header(name, value)
            })
    };
    let json = Some("application/json");
    let requests = [
        Request::get("/"),
        Request::get("/").header(HOST, "evil.example:5839"),
        Request::get("/events").header(HOST, "127.0.0.1:80"),
        Request::get("/files/1/0").header(HOST, "evil.example:5839"),
        Request::get("/unknown/path").header(HOST, "evil.example:5839"),
        answer(Some("evil.example:5839"), Some(ORIGIN_OK), json),
        answer(Some(HOST_OK), Some("http://evil.example"), json),
        answer(Some(HOST_OK), Some("http://localhost:5839"), json),
        answer(Some(HOST_OK), Some("null"), json),
        answer(Some(HOST_OK), None, json),
        answer(Some(HOST_OK), Some(ORIGIN_OK), Some("text/plain")),
        answer(Some(HOST_OK), Some(ORIGIN_OK), None),
        write,
    ];
    for request in requests {
        let shown = format!("{request:?}");
        let response = send(&hub, request, r#"{"item":1,"text":"Yes"}"#).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{shown}");
    }
    assert_eq!(answer_to(&hub, "1"), Answer::Open { later: false });

    let (hub, units) = managing();
    for path in ["/start", "/stop"] {
        let request = Request::post(path)
            .header(HOST, HOST_OK)
            .header(ORIGIN, "http://evil.example")
            .header(CONTENT_TYPE, "application/json");
        let body = r#"{"repo":"utsikt","resume":false,"run":"run-1"}"#;
        let response = send(&hub, request, body).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(units.started(), []);
}

#[tokio::test]
async fn an_issue_is_handed_to_its_repo() {
    let issues = MemoryFiles::default();
    issues.put(
        "/projects/utsikt/issues",
        &[
            ("0008-a.md", "---\nstatus: open\n---\n# Typed events\n"),
            ("0009-b.md", "---\nstatus: doing\n---\n# Hooks\n"),
        ],
    );
    let repo = Repo {
        name: "utsikt".parse().unwrap(),
        dir: "/projects/utsikt".into(),
        read: vec![],
        memory: Bytes::gb(8),
        ssh: vec![],
        color: None,
        commands: Default::default(),
    };
    let units = MemoryUnits::new(now);
    let hub = Hub::open(
        MemoryLog::default(),
        FileStore::new(MemoryStorage::default()),
        now,
        Utc,
        Runner::new(vec![repo], units.clone()),
        no_sessions(),
        issues,
        goals::MemoryFiles::default(),
        hub::Stores::in_memory(),
        vec![],
    )
    .unwrap();
    hub.refresh_issues();
    hub.refresh_sessions();
    let unknown = "mdma is not on the list of repos that Ludwig starts sessions for";
    let handed = "#8 of utsikt was handed over in 1, which has no reply yet";
    for (body, status, error) in [
        (r#"{"repo":"utsikt","issue":8}"#, 204, ""),
        (r#"{"repo":"utsikt","issue":8}"#, 409, handed),
        (
            r#"{"repo":"utsikt","issue":9}"#,
            409,
            "#9 of utsikt is doing, not open",
        ),
        (
            r#"{"repo":"utsikt","issue":7}"#,
            404,
            "utsikt has no issue #7 that can be read now",
        ),
        (r#"{"repo":"mdma","issue":8}"#, 404, unknown),
    ] {
        let response = send(&hub, post("/work"), body).await;
        assert_eq!(response.status(), status, "{body}");
        if status != 204 {
            assert_eq!(error_of(response).await, error);
        }
    }
    assert_eq!(units.started().len(), 1);
    for body in [
        "nonsense",
        r#"{"repo":"utsikt","issue":"x"}"#,
        r#"{"repo":"utsikt"}"#,
    ] {
        let response = send(&hub, post("/work"), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
}

const HOST_LAN: &str = "host.local:5840";
const ORIGIN_LAN: &str = "https://host.local:5840";

fn network() -> Network {
    Network {
        pair_url: "https://host.local:5840/pair".into(),
        ca_pem: "-----BEGIN CERTIFICATE-----\n…".into(),
        fingerprint: "AB:CD".into(),
    }
}

async fn on_lan(hub: &Hub, request: Builder, body: &str) -> Response {
    let request = request.body(Body::from(body.to_owned())).unwrap();
    let door = Door::Lan {
        names: vec!["host.local".into(), "ludwig.local".into()],
        port: 5840,
    };
    router(hub.clone(), door).oneshot(request).await.unwrap()
}

async fn on_this_computer(hub: &Hub, request: Builder, body: &str) -> Response {
    let request = request.body(Body::from(body.to_owned())).unwrap();
    let door = Door::Local {
        port: 5839,
        network: Some(network()),
    };
    router(hub.clone(), door).oneshot(request).await.unwrap()
}

fn lan_get(path: &str) -> Builder {
    Request::get(path).header(HOST, HOST_LAN)
}

fn lan_post(path: &str) -> Builder {
    Request::post(path)
        .header(HOST, HOST_LAN)
        .header(ORIGIN, ORIGIN_LAN)
        .header(CONTENT_TYPE, "application/json")
}

fn with_key(request: Builder, cookie: &str) -> Builder {
    request.header(COOKIE, format!("theme=dark; {cookie}"))
}

/// A device paired through the network door: its cookie, as the browser sends it back.
async fn paired(hub: &Hub, name: &str) -> String {
    let code = hub.pairing_code().to_string();
    let body = format!(r#"{{"code":"{code}","name":"{name}"}}"#);
    let response = on_lan(hub, lan_post("/pair"), &body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let set = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    set.split(';').next().unwrap().to_owned()
}

async fn json_of(response: Response) -> serde_json::Value {
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn a_device_pairs_with_the_code_from_this_computer() {
    let hub = asked();
    let response = on_this_computer(&hub, post("/pairing"), "{}").await;
    assert_eq!(response.status(), StatusCode::OK);
    let pairing = json_of(response).await;
    let code = pairing["code"].as_str().unwrap().to_owned();
    assert_eq!(code.len(), 8);
    assert_eq!(
        pairing["url"],
        format!("https://host.local:5840/pair#{code}")
    );
    assert_eq!(pairing["fingerprint"], "AB:CD");
    let rows: Vec<&str> = pairing["qr"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.as_str().unwrap())
        .collect();
    let size = rows.len();
    assert!(
        size >= 21 && (size - 17).is_multiple_of(4),
        "a QR code's size: {size}"
    );
    assert!(
        rows.iter()
            .all(|row| row.len() == size && row.bytes().all(|b| b == b'0' || b == b'1'))
    );
    // The finder pattern in its corners: a dark ring, a light one, and a dark core.
    let finder = [
        "1111111", "1000001", "1011101", "1011101", "1011101", "1000001", "1111111",
    ];
    for (row, pattern) in rows.iter().zip(finder) {
        assert!(row.starts_with(pattern) && row.ends_with(pattern), "{row}");
    }
    assert_eq!(qr_of(pairing["url"].as_str().unwrap()).unwrap(), rows);
    let view = serde_json::to_string(&**hub.subscribe().unwrap().borrow()).unwrap();
    assert!(!view.contains(&code) && !view.contains(rows[8]));

    let pair = |code: &str, name: &str| format!(r#"{{"code":"{code}","name":"{name}"}}"#);
    let wrong = on_lan(&hub, lan_post("/pair"), &pair("AAAAAAAA", "Phone")).await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    assert!(!wrong.headers().contains_key(SET_COOKIE));
    let unnamed = on_lan(&hub, lan_post("/pair"), &pair(&code, " ")).await;
    assert_eq!(unnamed.status(), StatusCode::BAD_REQUEST);
    let response = on_lan(&hub, lan_post("/pair"), &pair(&code, "Phone")).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let set = response.headers()[SET_COOKIE].to_str().unwrap();
    let (cookie, attributes) = set.split_once("; ").unwrap();
    assert!(
        cookie.starts_with("__Host-ludwig=") && cookie.len() == 14 + 43,
        "{cookie}"
    );
    assert_eq!(
        attributes,
        "Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age=34560000"
    );
    let again = on_lan(&hub, lan_post("/pair"), &pair(&code, "Tablet")).await;
    assert_eq!(again.status(), StatusCode::GONE);

    let response = on_lan(&hub, with_key(lan_get("/"), cookie), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[SET_COOKIE], set, "renewed on use");
    let body = r#"{"item":1,"text":"Yes"}"#;
    let response = on_lan(&hub, with_key(lan_post("/replies"), cookie), body).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        answer_to(&hub, "1"),
        Answer::Closed {
            reply: Some("Yes".into()),
            amended: false,
        }
    );
    let view = hub.subscribe().unwrap().borrow().clone();
    assert_eq!(view.devices.len(), 1);
    assert_eq!(view.devices[0].name, "Phone");
}

#[tokio::test]
async fn nothing_but_pairing_without_a_paired_device() {
    let hub = asked();
    for request in [
        lan_get("/"),
        lan_get("/index.html"),
        lan_get("/main.js"),
        lan_get("/events"),
        lan_get("/files/1/0"),
        lan_post("/replies"),
        lan_post("/revoke"),
        with_key(lan_get("/"), "__Host-ludwig=not-a-key"),
        with_key(lan_get("/"), &format!("__Host-ludwig={}", "A".repeat(43))),
    ] {
        let shown = format!("{request:?}");
        let response = on_lan(&hub, request, r#"{"item":1,"text":"Yes"}"#).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{shown}");
        assert_eq!(error_of(response).await, "this device is not paired");
    }
    assert_eq!(answer_to(&hub, "1"), Answer::Open { later: false });

    let page = lan_get("/").header(ACCEPT, "text/html,application/xhtml+xml");
    let response = on_lan(&hub, page, "").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("url=/pair"));

    let variants = [
        Request::head("/pair"),
        Request::head("/"),
        Request::head("/pair.js"),
        Request::options("/pair"),
        Request::options("/"),
        Request::put("/pair"),
        Request::delete("/pair"),
        Request::get("/pair/"),
        Request::get("/pair.js/"),
        Request::get("//pair"),
        Request::get("/p%61ir"),
        Request::get("/%70air"),
        Request::get("/pair%2Ejs"),
        Request::get("/vendor/..%2Fpair"),
        Request::get("/pair;x"),
        Request::post("/pair/"),
        Request::post("/p%61ir"),
        Request::post("/pairing"),
    ];
    for request in variants {
        let request = request
            .header(HOST, HOST_LAN)
            .header(ORIGIN, ORIGIN_LAN)
            .header(CONTENT_TYPE, "application/json");
        let shown = format!("{request:?}");
        let response = on_lan(&hub, request, "{}").await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{shown}");
    }
    let response = on_lan(&hub, lan_get("/pair"), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    for public in PAIRING_ASSETS {
        let response = on_lan(&hub, lan_get(public), "").await;
        assert_eq!(response.status(), StatusCode::OK, "{public}");
    }
}

#[tokio::test]
async fn the_network_door_keeps_other_hosts_and_sites_out() {
    let hub = asked();
    let cookie = paired(&hub, "Phone").await;
    let body = r#"{"item":1,"text":"Yes"}"#;
    let gets = [
        "127.0.0.1:5840",
        "host.local:5839",
        "evil.example:5840",
        "host.local",
    ];
    for host in gets {
        let request = with_key(Request::get("/").header(HOST, host), &cookie);
        let response = on_lan(&hub, request, "").await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{host}");
    }
    let other = with_key(Request::get("/").header(HOST, "ludwig.local:5840"), &cookie);
    assert_eq!(on_lan(&hub, other, "").await.status(), StatusCode::OK);
    // Over HTTP/2 the host is the URI's authority.
    let http2 = |uri: &str| with_key(Request::get(uri), &cookie);
    let response = on_lan(&hub, http2("https://host.local:5840/"), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = on_lan(&hub, http2("https://evil.example:5840/"), "").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let both = http2("https://host.local:5840/").header(HOST, "evil.example:5840");
    assert_eq!(on_lan(&hub, both, "").await.status(), StatusCode::FORBIDDEN);
    for origin in [
        "http://host.local:5840",
        "https://evil.example",
        "https://ludwig.local:5840",
        "null",
    ] {
        let request = Request::post("/replies")
            .header(HOST, HOST_LAN)
            .header(ORIGIN, origin)
            .header(CONTENT_TYPE, "application/json");
        let response = on_lan(&hub, with_key(request, &cookie), body).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin}");
    }
    let request = Request::post("/replies")
        .header(HOST, HOST_LAN)
        .header(ORIGIN, ORIGIN_LAN)
        .header(CONTENT_TYPE, "text/plain");
    let response = on_lan(&hub, with_key(request, &cookie), body).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let code = hub.pairing_code().to_string();
    let pairing = Request::post("/pair")
        .header(HOST, HOST_LAN)
        .header(ORIGIN, "https://evil.example")
        .header(CONTENT_TYPE, "application/json");
    let body = format!(r#"{{"code":"{code}","name":"Evil"}}"#);
    let response = on_lan(&hub, pairing, &body).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(answer_to(&hub, "1"), Answer::Open { later: false });
}

#[tokio::test]
async fn pairing_starts_only_on_this_computer() {
    let hub = asked();
    let cookie = paired(&hub, "Phone").await;
    let pairing = on_lan(&hub, with_key(lan_post("/pairing"), &cookie), "{}").await;
    assert_eq!(pairing.status(), StatusCode::FORBIDDEN);
    let authority = on_lan(&hub, with_key(lan_get("/ca.crt"), &cookie), "").await;
    assert_eq!(authority.status(), StatusCode::FORBIDDEN);

    let response = on_this_computer(&hub, get("/ca.crt"), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[CONTENT_TYPE],
        "application/x-x509-ca-cert"
    );
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(body, network().ca_pem.as_bytes());

    let response = send(&hub, post("/pairing"), "{}").await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(error_of(response).await.contains("page.json"));
    let response = send(&hub, get("/ca.crt"), "").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    for path in ["/pair", "/pairing"] {
        let request = Request::post(path)
            .header(HOST, HOST_OK)
            .header(ORIGIN, "http://evil.example")
            .header(CONTENT_TYPE, "application/json");
        let response = on_this_computer(&hub, request, "{}").await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn a_revoked_device_is_out_and_its_stream_ends() {
    let hub = asked();
    let phone = paired(&hub, "Phone").await;
    let tablet = paired(&hub, "Tablet").await;
    let response = on_lan(&hub, with_key(lan_get("/events"), &phone), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut events = response.into_body().into_data_stream();
    let mut tablets = on_lan(&hub, with_key(lan_get("/events"), &tablet), "")
        .await
        .into_body()
        .into_data_stream();
    for events in [&mut events, &mut tablets] {
        next_event(events).await.unwrap();
        assert_eq!(
            next_event(events).await.as_deref(),
            Some("event: door\ndata: lan\n\n")
        );
        next_event(events).await.unwrap();
    }

    let unknown = on_lan(
        &hub,
        with_key(lan_post("/revoke"), &tablet),
        r#"{"device":9}"#,
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let revoke = with_key(lan_post("/revoke"), &tablet);
    let response = on_lan(&hub, revoke, r#"{"device":1}"#).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(next_event(&mut events).await, None);
    let view = next_event(&mut tablets).await.unwrap();
    assert!(
        view.contains(r#""devices":[{"id":2,"name":"Tablet""#),
        "{view}"
    );

    let response = on_lan(&hub, with_key(lan_get("/"), &phone), "").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = on_lan(&hub, with_key(lan_get("/"), &tablet), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(&hub, post("/revoke"), r#"{"device":2}"#).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(next_event(&mut tablets).await, None);
}
