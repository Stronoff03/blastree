//! A small blocking GitHub REST client: the handful of calls `blastree
//! github` makes. The token is only ever sent in the `Authorization` header
//! and never appears in errors or logs.

use std::{fmt, time::Duration};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use ureq::Agent;

const USER_AGENT: &str = concat!("blastree/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// The API answered with a non-success status.
    Status { status: u16, message: String },
    /// The request did not complete or the response did not parse.
    Transport(String),
}

impl ApiError {
    /// The token lacks a permission (fork pull requests, read-only tokens).
    pub fn is_permission(&self) -> bool {
        matches!(
            self,
            Self::Status {
                status: 401 | 403 | 404,
                ..
            }
        )
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status { status, message } => write!(f, "HTTP {status}: {message}"),
            Self::Transport(message) => f.write_str(message),
        }
    }
}

pub struct Api {
    agent: Agent,
    base_url: String,
    token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub login: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub body: Option<String>,
    pub user: Option<User>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CheckRun {
    pub id: u64,
}

#[derive(Deserialize)]
struct ErrorBody {
    message: Option<String>,
}

impl Api {
    pub fn new(base_url: &str, token: &str) -> Self {
        let agent: Agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Self {
            agent,
            base_url: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Sends a request; `body` is JSON.
    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<T, ApiError> {
        let url = self.url(path);
        let auth = format!("Bearer {}", self.token);
        let transport = |e: ureq::Error| ApiError::Transport(format!("{method} {path}: {e}"));
        let mut response = match (method, body) {
            ("GET", _) => self
                .agent
                .get(&url)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header("Authorization", &auth)
                .call()
                .map_err(transport)?,
            (_, body) => {
                let request = match method {
                    "POST" => self.agent.post(&url),
                    "PATCH" => self.agent.patch(&url),
                    other => {
                        return Err(ApiError::Transport(format!("unsupported method {other}")));
                    }
                };
                request
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .header("Authorization", &auth)
                    .header("Content-Type", "application/json")
                    .send(body.unwrap_or_default().as_bytes())
                    .map_err(transport)?
            }
        };
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| ApiError::Transport(format!("{method} {path}: {e}")))?;
        if !(200..300).contains(&status) {
            let message = serde_json::from_str::<ErrorBody>(&text)
                .ok()
                .and_then(|b| b.message)
                .unwrap_or_else(|| "request failed".to_string());
            return Err(ApiError::Status {
                status,
                message: format!("{method} {path}: {message}"),
            });
        }
        serde_json::from_str(&text)
            .map_err(|e| ApiError::Transport(format!("{method} {path}: unexpected response: {e}")))
    }

    fn send<B: Serialize, T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: &B,
    ) -> Result<T, ApiError> {
        let json = serde_json::to_string(body).expect("request bodies serialize");
        self.call(method, path, Some(json))
    }

    /// The login of the token's user; fails for the `GITHUB_TOKEN` of
    /// Actions, which is an app installation token.
    pub fn current_user(&self) -> Result<User, ApiError> {
        self.call("GET", "/user", None)
    }

    /// Every comment of an issue or pull request, oldest first.
    pub fn issue_comments(&self, repo: &str, number: u64) -> Result<Vec<Comment>, ApiError> {
        let mut all = Vec::new();
        for page in 1.. {
            let batch: Vec<Comment> = self.call(
                "GET",
                &format!("/repos/{repo}/issues/{number}/comments?per_page=100&page={page}"),
                None,
            )?;
            let done = batch.len() < 100;
            all.extend(batch);
            if done {
                break;
            }
        }
        Ok(all)
    }

    pub fn create_comment(&self, repo: &str, number: u64, body: &str) -> Result<Comment, ApiError> {
        self.send(
            "POST",
            &format!("/repos/{repo}/issues/{number}/comments"),
            &serde_json::json!({ "body": body }),
        )
    }

    pub fn update_comment(&self, repo: &str, id: u64, body: &str) -> Result<Comment, ApiError> {
        self.send(
            "PATCH",
            &format!("/repos/{repo}/issues/comments/{id}"),
            &serde_json::json!({ "body": body }),
        )
    }

    pub fn create_check_run<B: Serialize>(
        &self,
        repo: &str,
        body: &B,
    ) -> Result<CheckRun, ApiError> {
        self.send("POST", &format!("/repos/{repo}/check-runs"), body)
    }

    pub fn update_check_run<B: Serialize>(
        &self,
        repo: &str,
        id: u64,
        body: &B,
    ) -> Result<CheckRun, ApiError> {
        self.send("PATCH", &format!("/repos/{repo}/check-runs/{id}"), body)
    }
}
