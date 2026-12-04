//! End-to-end tests of `blastree github` (SPEC §10) against a fake GitHub
//! API on localhost: comment upsert, check run batches, fork and permission
//! fallbacks, step outputs and the job summary.

mod common;

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    process::Output,
    sync::{Arc, Mutex},
};

use common::{Repo, isolate};
use serde_json::{Value, json};

const MARKER: &str = "<!-- blastree:report -->";
const TOKEN: &str = "test-token-123";

#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

impl Request {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

type Handler = dyn Fn(&Request) -> (u16, Value) + Send + Sync;

/// A one-request-per-connection HTTP/1.1 server answering with `handler`.
struct FakeGitHub {
    url: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeGitHub {
    fn start(handler: impl Fn(&Request) -> (u16, Value) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let handler: Box<Handler> = Box::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some(request) = read_request(&mut stream) else {
                    continue;
                };
                let (status, body) = handler(&request);
                log.lock().unwrap().push(request);
                let body = body.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.flush();
            }
        });
        Self { url, requests }
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// `METHOD path` of every request, path without the query.
    fn calls(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|r| format!("{} {}", r.method, r.path.split('?').next().unwrap()))
            .collect()
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut length = 0usize;
    let mut authorization = None;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':')?;
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().ok()?,
            "authorization" => authorization = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        authorization,
        body: String::from_utf8(body).ok()?,
    })
}

/// A run of `blastree github` and the files the runner would read.
struct Run {
    output: Output,
    summary: String,
    outputs: String,
}

impl Run {
    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.output.stdout).into_owned()
    }
}

fn event(repo: &Repo, head_repo: &str) -> PathBuf {
    let base = repo.git(&["rev-parse", "main"]).trim().to_string();
    let head = repo.git(&["rev-parse", "feature"]).trim().to_string();
    let path = repo.home.join("event.json");
    let event = json!({
        "action": "synchronize",
        "pull_request": {
            "number": 7,
            "base": { "sha": base, "ref": "main", "repo": { "full_name": "o/r" } },
            "head": { "sha": head, "ref": "feature", "repo": { "full_name": head_repo } }
        }
    });
    std::fs::write(&path, event.to_string()).unwrap();
    path
}

fn github(repo: &Repo, api: &FakeGitHub, head_repo: &str, args: &[&str]) -> Run {
    let event = event(repo, head_repo);
    let summary = repo.home.join("summary.md");
    let outputs = repo.home.join("outputs.txt");
    let _ = std::fs::remove_file(&summary);
    let _ = std::fs::remove_file(&outputs);
    let output = isolate(
        &mut std::process::Command::new(env!("CARGO_BIN_EXE_blastree")),
        &repo.home,
    )
    .current_dir(&repo.dir)
    .arg("github")
    .args(args)
    .env("GITHUB_EVENT_PATH", &event)
    .env("GITHUB_TOKEN", TOKEN)
    .env("GITHUB_API_URL", &api.url)
    .env("GITHUB_SERVER_URL", "https://github.com")
    .env("GITHUB_REPOSITORY", "o/r")
    .env("GITHUB_STEP_SUMMARY", &summary)
    .env("GITHUB_OUTPUT", &outputs)
    .output()
    .unwrap();
    Run {
        output,
        summary: std::fs::read_to_string(&summary).unwrap_or_default(),
        outputs: std::fs::read_to_string(&outputs).unwrap_or_default(),
    }
}

/// The API of a repository the token can write to; `comments` is what the
/// pull request already has.
fn writable_api(comments: Value) -> FakeGitHub {
    FakeGitHub::start(move |r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/user") => (
            403,
            json!({ "message": "Resource not accessible by integration" }),
        ),
        ("GET", p) if p.starts_with("/repos/o/r/issues/7/comments") => (200, comments.clone()),
        ("POST", "/repos/o/r/issues/7/comments") => (201, json!({ "id": 99 })),
        ("PATCH", p) if p.starts_with("/repos/o/r/issues/comments/") => (200, json!({ "id": 12 })),
        ("POST", "/repos/o/r/check-runs") => (201, json!({ "id": 5 })),
        ("PATCH", "/repos/o/r/check-runs/5") => (200, json!({ "id": 5 })),
        _ => (404, json!({ "message": "Not Found" })),
    })
}

#[test]
fn creates_the_comment_and_check_run() {
    let repo = Repo::scenario("moved_export");
    let api = writable_api(json!([]));
    let run = github(&repo, &api, "o/r", &[]);
    assert_eq!(
        run.output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&run.output.stderr)
    );
    assert_eq!(
        api.calls(),
        [
            "GET /user",
            "GET /repos/o/r/issues/7/comments",
            "POST /repos/o/r/issues/7/comments",
            "POST /repos/o/r/check-runs",
        ]
    );
    let requests = api.requests();
    assert!(
        requests
            .iter()
            .all(|r| r.authorization.as_deref() == Some(&format!("Bearer {TOKEN}")))
    );

    let head = repo.git(&["rev-parse", "feature"]).trim().to_string();
    let comment = requests[2].json()["body"].as_str().unwrap().to_string();
    assert!(comment.starts_with(MARKER));
    assert!(comment.contains("`main (") && comment.contains("`feature ("));
    assert!(
        comment.contains(&format!(
            "(https://github.com/o/r/blob/{head}/src/strings.ts#L1-L3)"
        )),
        "{comment}"
    );

    let check_run = requests[3].json();
    assert_eq!(check_run["name"], "Blastree");
    assert_eq!(check_run["head_sha"], head.as_str());
    assert_eq!(check_run["status"], "completed");
    assert_eq!(check_run["conclusion"], "neutral");
    assert_eq!(
        check_run["output"]["title"],
        "Risk 33/100 (medium): 1 breaking, 0 behavioral"
    );
    let annotations = check_run["output"]["annotations"].as_array().unwrap();
    let levels: Vec<&str> = annotations
        .iter()
        .map(|a| a["annotation_level"].as_str().unwrap())
        .collect();
    assert_eq!(levels, ["failure", "failure", "failure"]);
    assert_eq!(annotations[0]["path"], "src/pages/post.ts");
    assert_eq!(annotations[0]["title"], "BLAST002 Dangling reference");

    assert!(run.summary.starts_with(MARKER));
    assert_eq!(
        run.outputs,
        "risk-score=33\nrisk-band=medium\nbreaking-count=1\n"
    );
    let stdout = run.stdout();
    assert!(!stdout.contains("::error"), "{stdout}");
    assert!(!stdout.contains(TOKEN));
    assert!(!String::from_utf8_lossy(&run.output.stderr).contains(TOKEN));
}

#[test]
fn updates_its_own_comment_and_fails_the_gate() {
    let repo = Repo::scenario("moved_export");
    let api = writable_api(json!([
        { "id": 10, "body": format!("> {MARKER}\n> quoted"), "user": { "login": "github-actions[bot]" } },
        { "id": 11, "body": format!("{MARKER}\nby a person"), "user": { "login": "someone" } },
        { "id": 12, "body": format!("{MARKER}\nold report"), "user": { "login": "github-actions[bot]" } }
    ]));
    let json_path = repo.home.join("report.json");
    let run = github(
        &repo,
        &api,
        "o/r",
        &[
            "--fail-on-breaking",
            "--out-json",
            json_path.to_str().unwrap(),
        ],
    );
    assert_eq!(run.output.status.code(), Some(1));
    assert_eq!(
        api.calls(),
        [
            "GET /user",
            "GET /repos/o/r/issues/7/comments",
            "PATCH /repos/o/r/issues/comments/12",
            "POST /repos/o/r/check-runs",
        ]
    );
    assert_eq!(api.requests()[3].json()["conclusion"], "failure");
    assert!(
        run.outputs
            .ends_with(&format!("report-json={}\n", json_path.display()))
    );
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(report["base"]["requested"], "main");
    assert_eq!(report["head"]["requested"], "feature");
}

#[test]
fn fork_pull_requests_use_workflow_commands() {
    let repo = Repo::scenario("moved_export");
    let api = writable_api(json!([]));
    let run = github(&repo, &api, "fork/r", &[]);
    assert_eq!(run.output.status.code(), Some(0));
    assert!(api.calls().is_empty(), "{:?}", api.calls());
    let stdout = run.stdout();
    assert!(stdout.contains("::notice title=Blastree::Pull request from a fork"));
    assert!(
        stdout.contains(
            "::error file=src/pages/post.ts,line=1,endLine=1,title=BLAST002 Dangling reference::"
        ),
        "{stdout}"
    );
    assert!(run.summary.starts_with(MARKER));
}

#[test]
fn permission_errors_do_not_fail_the_job() {
    let repo = Repo::scenario("moved_export");
    let api = FakeGitHub::start(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", p) if p.starts_with("/repos/") => (200, json!([])),
        _ => (
            403,
            json!({ "message": "Resource not accessible by integration" }),
        ),
    });
    let run = github(&repo, &api, "o/r", &[]);
    assert_eq!(run.output.status.code(), Some(0));
    let stdout = run.stdout();
    assert!(
        stdout.contains(
            "::warning title=Blastree::Could not update the pull request comment: HTTP 403"
        ),
        "{stdout}"
    );
    assert!(stdout.contains("::warning title=Blastree::Could not create the check run: HTTP 403"));
    assert!(stdout.contains("::error file=src/pages/post.ts,line=1"));
    assert!(run.summary.starts_with(MARKER));
}

#[test]
fn annotations_are_sent_fifty_at_a_time() {
    let repo = Repo::new("many_annotations");
    let source = |value: u32| {
        (0..60)
            .map(|i| format!("export function f{i}() {{\n  return {value};\n}}\n"))
            .collect::<String>()
    };
    repo.write("src/many.ts", &source(1));
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("src/many.ts", &source(2));
    repo.commit("head");

    let api = writable_api(json!([]));
    let run = github(&repo, &api, "o/r", &["--no-comment"]);
    assert_eq!(run.output.status.code(), Some(0));
    assert_eq!(
        api.calls(),
        [
            "POST /repos/o/r/check-runs",
            "PATCH /repos/o/r/check-runs/5"
        ]
    );
    let requests = api.requests();
    let count = |r: &Request| r.json()["output"]["annotations"].as_array().unwrap().len();
    assert_eq!(count(&requests[0]), 50);
    assert_eq!(count(&requests[1]), 10);
    assert_eq!(
        requests[1].json()["output"]["title"],
        requests[0].json()["output"]["title"]
    );
}

#[test]
fn without_a_token_the_report_goes_to_the_summary() {
    let repo = Repo::scenario("moved_export");
    let api = writable_api(json!([]));
    let run = github(&repo, &api, "o/r", &["--token-env", "NO_SUCH_TOKEN_VAR"]);
    assert_eq!(run.output.status.code(), Some(0));
    assert!(api.calls().is_empty());
    let stdout = run.stdout();
    assert!(stdout.contains("::warning title=Blastree::$NO_SUCH_TOKEN_VAR is not set"));
    assert!(stdout.contains("::error file=src/pages/post.ts"));
    assert!(run.summary.starts_with(MARKER));
}

#[test]
fn events_without_a_pull_request_exit_with_2() {
    let repo = Repo::scenario("moved_export");
    let path = repo.home.join("push.json");
    std::fs::write(&path, r#"{"ref":"refs/heads/main"}"#).unwrap();
    let output = repo.blastree(&["github", "--event-path", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no pull request"));
}
