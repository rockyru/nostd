use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agents::acp::{push_coalesced_event, MAX_EVENTS};
use crate::agents::prompt_input::PromptAttachment;
use crate::agents::protocol::{AgentEvent, BoundedStderrBuffer, Provider};
use crate::agents::redaction::redact_secrets;
use crate::agents::secrets::{
    load_ollama_config, resolve_api_key, validate_ollama_endpoint, OsKeyringSecretStore,
};
use crate::agents::workflow::{AgentWorkflowConfig, CONCISE_HTTP_SYSTEM_PROMPT};
use crate::error::AppError;

const DEFAULT_STDERR_CAP_BYTES: usize = 64 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HttpModelInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OllamaConfigStatus {
    pub endpoint: String,
    pub reachable: bool,
    pub models: Vec<HttpModelInfo>,
}

#[derive(Debug, Clone)]
struct ChatMessage {
    role: String,
    text: String,
    attachments: Vec<PromptAttachment>,
}

pub fn curated_models_for(provider: Provider) -> Vec<HttpModelInfo> {
    match provider {
        Provider::OpenRouter => vec![
            ("anthropic/claude-sonnet-4.5", "Claude Sonnet 4.5"),
            ("openai/gpt-5", "GPT-5"),
            ("google/gemini-2.5-pro", "Gemini 2.5 Pro"),
            ("deepseek/deepseek-r1", "DeepSeek R1"),
        ]
        .into_iter()
        .map(|(id, name)| HttpModelInfo {
            id: id.to_string(),
            name: name.to_string(),
        })
        .collect(),
        Provider::OpenAiApi => vec![
            ("gpt-5", "GPT-5"),
            ("gpt-5-mini", "GPT-5 mini"),
            ("o3", "o3"),
            ("o4-mini", "o4-mini"),
            ("gpt-4.1", "GPT-4.1"),
        ]
        .into_iter()
        .map(|(id, name)| HttpModelInfo {
            id: id.to_string(),
            name: name.to_string(),
        })
        .collect(),
        Provider::AnthropicApi => vec![
            ("claude-sonnet-4-5", "Claude Sonnet 4.5"),
            ("claude-opus-4-5", "Claude Opus 4.5"),
            ("claude-haiku-4-5", "Claude Haiku 4.5"),
        ]
        .into_iter()
        .map(|(id, name)| HttpModelInfo {
            id: id.to_string(),
            name: name.to_string(),
        })
        .collect(),
        _ => Vec::new(),
    }
}

/// Timeouts and error handling for [`http_agent`].
struct Timeouts {
    connect: Option<Duration>,
    /// The whole request, body included.
    global: Option<Duration>,
    /// Each read of the response: a stream may run as long as data keeps coming.
    per_read: Option<Duration>,
    /// An HTTP 4xx/5xx is an `Err`. When false it comes back as a response, so its body can be read.
    status_as_error: bool,
}

impl Timeouts {
    const STATUS_AS_ERROR: Timeouts = Timeouts {
        connect: None,
        global: None,
        per_read: None,
        status_as_error: true,
    };
}

/// An HTTP agent on native TLS with the operating system's trusted roots, as with ureq 2's
/// `native-tls` feature. ureq 3 defaults to rustls, which is not compiled in here, so without
/// this every HTTPS call would fail.
fn http_agent(t: Timeouts) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(t.status_as_error)
        .timeout_connect(t.connect)
        .timeout_global(t.global)
        .timeout_per_read(t.per_read)
        .build()
        .into()
}

pub fn probe_ollama_models(
    endpoint: &str,
    timeout: Duration,
) -> Result<Vec<HttpModelInfo>, AppError> {
    let valid = validate_ollama_endpoint(endpoint)?;
    let url = format!("{valid}/api/tags");
    let agent = http_agent(Timeouts {
        connect: Some(timeout.min(Duration::from_millis(800))),
        global: Some(timeout),
        ..Timeouts::STATUS_AS_ERROR
    });
    let mut resp = agent
        .get(&url)
        .call()
        .map_err(|e| AppError::AgentError(format!("Ollama unreachable at {valid}: {e}")))?;
    let val: Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| AppError::AgentError(format!("Invalid Ollama /api/tags JSON: {e}")))?;
    let mut out = Vec::new();
    if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        for item in arr {
            let id = item
                .get("name")
                .or_else(|| item.get("model"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(id) = id {
                out.push(HttpModelInfo {
                    id: id.to_string(),
                    name: id.to_string(),
                });
            }
        }
    }
    Ok(out)
}

pub fn get_ollama_config_status() -> OllamaConfigStatus {
    let cfg = load_ollama_config();
    match probe_ollama_models(&cfg.endpoint, Duration::from_millis(600)) {
        Ok(models) => OllamaConfigStatus {
            endpoint: cfg.endpoint,
            reachable: true,
            models,
        },
        Err(_) => OllamaConfigStatus {
            endpoint: cfg.endpoint,
            reachable: false,
            models: Vec::new(),
        },
    }
}

pub struct HttpProviderClient {
    provider: Provider,
    endpoint: String,
    api_key: Option<String>,
    model: Mutex<String>,
    messages: Mutex<Vec<ChatMessage>>,
    events: Mutex<Vec<AgentEvent>>,
    next_seq: AtomicU64,
    stderr_buffer: Mutex<BoundedStderrBuffer>,
    cancel_flag: Arc<AtomicBool>,
    started_turn: AtomicBool,
}

impl fmt::Debug for HttpProviderClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpProviderClient")
            .field("provider", &self.provider)
            .field("endpoint", &self.endpoint)
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

impl HttpProviderClient {
    pub fn new(provider: Provider) -> Result<Self, AppError> {
        let (endpoint, api_key) = match provider {
            Provider::Local => {
                let cfg = load_ollama_config();
                (validate_ollama_endpoint(&cfg.endpoint)?, None)
            }
            Provider::OpenRouter | Provider::OpenAiApi | Provider::AnthropicApi => {
                let base = match provider {
                    Provider::OpenRouter => "https://openrouter.ai/api/v1",
                    Provider::OpenAiApi => "https://api.openai.com/v1",
                    Provider::AnthropicApi => "https://api.anthropic.com/v1",
                    _ => unreachable!(),
                };
                let store = OsKeyringSecretStore;
                let (key, _) = resolve_api_key(&store, provider)?.ok_or_else(|| {
                    AppError::AgentError(format!(
                        "Authentication required: configure {} API key in Settings -> AI Providers. No automatic fallback.",
                        Self::label_for(provider)
                    ))
                })?;
                (base.to_string(), Some(key))
            }
            _ => {
                return Err(AppError::AgentError(format!(
                    "Provider {:?} does not use HTTP transport",
                    provider
                )));
            }
        };

        let default_model = curated_models_for(provider)
            .into_iter()
            .next()
            .map(|m| m.id)
            .unwrap_or_default();

        Ok(Self {
            provider,
            endpoint,
            api_key,
            model: Mutex::new(default_model),
            messages: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
            next_seq: AtomicU64::new(1),
            stderr_buffer: Mutex::new(BoundedStderrBuffer::new(DEFAULT_STDERR_CAP_BYTES)),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            started_turn: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub fn new_for_test(
        provider: Provider,
        endpoint: String,
        api_key: Option<String>,
        model: Option<String>,
    ) -> Self {
        let default_model = model.unwrap_or_else(|| {
            curated_models_for(provider)
                .into_iter()
                .next()
                .map(|m| m.id)
                .unwrap_or_else(|| "test-model".to_string())
        });
        Self {
            provider,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key,
            model: Mutex::new(default_model),
            messages: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
            next_seq: AtomicU64::new(1),
            stderr_buffer: Mutex::new(BoundedStderrBuffer::new(DEFAULT_STDERR_CAP_BYTES)),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            started_turn: AtomicBool::new(false),
        }
    }

    fn label_for(provider: Provider) -> &'static str {
        match provider {
            Provider::Local => "Ollama",
            Provider::OpenRouter => "OpenRouter",
            Provider::OpenAiApi => "OpenAI API",
            Provider::AnthropicApi => "Anthropic API",
            _ => "HTTP Provider",
        }
    }

    fn provider_label(&self) -> &'static str {
        Self::label_for(self.provider)
    }

    fn scrub_secret(&self, text: &str) -> String {
        let masked = match self.api_key.as_deref() {
            Some(key) if !key.is_empty() => text.replace(key, "[REDACTED]"),
            _ => text.to_string(),
        };
        redact_secrets(&masked)
    }

    fn push_stderr(&self, line: &str) {
        let scrubbed = self.scrub_secret(line);
        if let Ok(mut buf) = self.stderr_buffer.lock() {
            buf.push_line(&scrubbed);
        }
    }

    pub fn has_started_turn(&self) -> bool {
        self.started_turn.load(Ordering::SeqCst)
    }

    pub fn events(&self) -> Vec<AgentEvent> {
        self.events.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn stderr_snapshot(&self) -> String {
        self.stderr_buffer
            .lock()
            .map(|b| b.joined())
            .unwrap_or_default()
    }

    pub fn push_local_event(&self, method: &str, payload: Value) {
        push_coalesced_event(
            &self.events,
            &self.next_seq,
            u64::MAX,
            method,
            payload,
            MAX_EVENTS,
        );
    }

    pub fn seed_events(&self, prior: Vec<AgentEvent>) {
        if prior.is_empty() {
            return;
        }
        let max_seq = prior.iter().map(|e| e.sequence).max().unwrap_or(0);
        let mut restored_msgs = Vec::new();
        let mut assistant_buf = String::new();
        for ev in &prior {
            if ev.method == "session/update" {
                let upd = ev.payload.get("update").unwrap_or(&ev.payload);
                let kind = upd
                    .get("sessionUpdate")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if matches!(kind, "agent_message_chunk" | "agent_message") {
                    if let Some(txt) = upd
                        .get("content")
                        .and_then(|c| c.get("text"))
                        .and_then(|t| t.as_str())
                    {
                        assistant_buf.push_str(txt);
                    }
                }
            }
        }
        if !assistant_buf.trim().is_empty() {
            restored_msgs.push(ChatMessage {
                role: "assistant".to_string(),
                text: assistant_buf,
                attachments: Vec::new(),
            });
        }
        if let Ok(mut msgs) = self.messages.lock() {
            *msgs = restored_msgs;
        }
        if let Ok(mut guard) = self.events.lock() {
            *guard = prior;
        }
        self.next_seq.store(max_seq + 1, Ordering::SeqCst);
        self.started_turn.store(true, Ordering::SeqCst);
    }

    pub fn set_model(&self, model_id: &str) -> Result<(), AppError> {
        let trimmed = model_id.trim();
        if trimmed.is_empty() || trimmed == "default" {
            return Ok(());
        }
        if let Ok(mut g) = self.model.lock() {
            *g = trimmed.to_string();
        }
        Ok(())
    }

    pub fn refresh_models(&self) -> Result<Vec<HttpModelInfo>, AppError> {
        let models = match self.provider {
            Provider::Local => {
                let fetched = if self.endpoint.starts_with("http://127.0.0.1")
                    || self.endpoint.starts_with("http://localhost")
                    || self.endpoint.starts_with("http://[::1]")
                {
                    let url = format!("{}/api/tags", self.endpoint);
                    let agent = http_agent(Timeouts {
                        global: Some(Duration::from_secs(3)),
                        ..Timeouts::STATUS_AS_ERROR
                    });
                    let mut resp = agent.get(&url).call().map_err(|e| {
                        AppError::AgentError(format!(
                            "Ollama unreachable at {}: {}",
                            self.endpoint,
                            self.scrub_secret(&e.to_string())
                        ))
                    })?;
                    let val: Value = resp.body_mut().read_json().map_err(|e| {
                        AppError::AgentError(format!("Invalid Ollama /api/tags JSON: {e}"))
                    })?;
                    parse_ollama_tags(&val)
                } else {
                    Vec::new()
                };
                if fetched.is_empty() {
                    return Err(AppError::AgentError(
                        "No Ollama models found. Pull a model (e.g. `ollama pull llama3.2`) and try again."
                            .into(),
                    ));
                }
                fetched
            }
            Provider::OpenRouter | Provider::OpenAiApi => {
                let fetched = self.fetch_openai_like_models().unwrap_or_default();
                if fetched.is_empty() {
                    curated_models_for(self.provider)
                } else {
                    merge_curated_and_fetched(curated_models_for(self.provider), fetched)
                }
            }
            Provider::AnthropicApi => curated_models_for(Provider::AnthropicApi),
            _ => Vec::new(),
        };

        if let Some(first) = models.first() {
            if let Ok(mut g) = self.model.lock() {
                if g.is_empty() {
                    *g = first.id.clone();
                }
            }
        }

        self.push_local_event("http/models", json!({ "models": models }));
        Ok(models)
    }

    fn fetch_openai_like_models(&self) -> Option<Vec<HttpModelInfo>> {
        let key = self.api_key.as_deref()?;
        let url = format!("{}/models", self.endpoint);
        let agent = http_agent(Timeouts {
            global: Some(Duration::from_secs(4)),
            ..Timeouts::STATUS_AS_ERROR
        });
        let mut req = agent
            .get(&url)
            .header("Authorization", &format!("Bearer {key}"));
        if self.provider == Provider::OpenRouter {
            req = req
                .header("HTTP-Referer", "https://github.com/rockyru/nostd")
                .header("X-Title", "nostd");
        }
        let mut resp = req.call().ok()?;
        let val: Value = resp.body_mut().read_json().ok()?;
        let data = val.get("data").and_then(|v| v.as_array())?;
        let mut out = Vec::new();
        for item in data.iter().take(60) {
            let Some(id) = item.get("id").and_then(|v| v.as_str()).map(str::trim) else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            out.push(HttpModelInfo {
                id: id.to_string(),
                name: name.to_string(),
            });
        }
        Some(out)
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn shutdown(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn prompt(
        &self,
        text: &str,
        attachments: &[PromptAttachment],
        model_override: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        self.prompt_with_workflow(
            text,
            attachments,
            model_override,
            &AgentWorkflowConfig::default(),
            timeout,
        )
    }

    pub fn prompt_with_workflow(
        &self,
        text: &str,
        attachments: &[PromptAttachment],
        model_override: Option<&str>,
        workflow: &AgentWorkflowConfig,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        self.started_turn.store(true, Ordering::SeqCst);

        if let Some(m) = model_override
            .map(str::trim)
            .filter(|m| !m.is_empty() && *m != "default")
        {
            self.set_model(m)?;
        }

        let active_model = self
            .model
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| String::new());
        if active_model.is_empty() {
            return Err(AppError::AgentError(format!(
                "No model selected or installed for {}",
                self.provider_label()
            )));
        }

        let user_msg = ChatMessage {
            role: "user".to_string(),
            text: text.to_string(),
            attachments: attachments.to_vec(),
        };
        let mut history = self
            .messages
            .lock()
            .map_err(|_| AppError::AgentError("Message history lock poisoned".into()))?
            .clone();
        history.push(user_msg.clone());

        let safe_wf = workflow.sanitized();
        let windowed_history = if safe_wf.enabled && safe_wf.http_max_history_messages > 0 {
            window_chat_history(&history, safe_wf.http_max_history_messages)
        } else {
            &history[..]
        };
        let system_prompt = (safe_wf.enabled && safe_wf.http_concise_system_prompt)
            .then_some(CONCISE_HTTP_SYSTEM_PROMPT);

        let min_coalesce_seq = self.next_seq.load(Ordering::SeqCst);
        let agent = http_agent(Timeouts {
            connect: Some(Duration::from_secs(10)),
            per_read: Some(timeout),
            status_as_error: false,
            ..Timeouts::STATUS_AS_ERROR
        });

        let resp = match self.provider {
            Provider::Local => {
                let url = format!("{}/api/chat", self.endpoint);
                let mut msgs = build_ollama_messages(windowed_history);
                if let Some(sys) = system_prompt {
                    msgs.insert(0, json!({ "role": "system", "content": sys }));
                }
                let body = json!({
                    "model": active_model,
                    "stream": true,
                    "messages": msgs,
                });
                agent
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .send_json(body)
            }
            Provider::OpenRouter | Provider::OpenAiApi => {
                let key = self.api_key.as_deref().ok_or_else(|| {
                    AppError::AgentError(format!(
                        "Authentication required: missing {} API key",
                        self.provider_label()
                    ))
                })?;
                let url = format!("{}/chat/completions", self.endpoint);
                let mut msgs = build_openai_messages(windowed_history);
                if let Some(sys) = system_prompt {
                    msgs.insert(0, json!({ "role": "system", "content": sys }));
                }
                let mut body = json!({
                    "model": active_model,
                    "stream": true,
                    "messages": msgs,
                });
                if self.provider == Provider::OpenAiApi {
                    body["stream_options"] = json!({ "include_usage": true });
                }
                let mut req = agent
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .header("Authorization", &format!("Bearer {key}"));
                if self.provider == Provider::OpenRouter {
                    req = req
                        .header("HTTP-Referer", "https://github.com/rockyru/nostd")
                        .header("X-Title", "nostd");
                }
                req.send_json(body)
            }
            Provider::AnthropicApi => {
                let key = self.api_key.as_deref().ok_or_else(|| {
                    AppError::AgentError(
                        "Authentication required: missing Anthropic API key".into(),
                    )
                })?;
                let url = format!("{}/messages", self.endpoint);
                let mut body = json!({
                    "model": active_model,
                    "max_tokens": 4096,
                    "stream": true,
                    "messages": build_anthropic_messages(windowed_history),
                });
                if let Some(sys) = system_prompt {
                    body["system"] = json!(sys);
                }
                agent
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01")
                    .send_json(body)
            }
            _ => {
                return Err(AppError::AgentError(format!(
                    "Unsupported HTTP provider {:?}",
                    self.provider
                )));
            }
        };

        let response = match resp {
            Ok(r) if !r.status().is_client_error() && !r.status().is_server_error() => r,
            Ok(err_resp) => {
                let code = err_resp.status().as_u16();
                let mut raw_body = String::new();
                let _ = err_resp
                    .into_body()
                    .into_reader()
                    .take(MAX_ERROR_BODY_BYTES as u64)
                    .read_to_string(&mut raw_body);
                let scrubbed = self.scrub_secret(raw_body.trim());
                self.push_stderr(&format!("HTTP {code}: {scrubbed}"));
                if code == 401 || code == 403 {
                    return Err(AppError::AgentError(format!(
                        "Authentication failed (HTTP {code}) for {}: {}. Check your API key in Settings; nostd will not fall back to another provider.",
                        self.provider_label(),
                        if scrubbed.is_empty() { "unauthorized" } else { &scrubbed }
                    )));
                }
                if code == 429 {
                    return Err(AppError::AgentError(format!(
                        "Rate limit or quota exceeded (HTTP 429) for {}: {}",
                        self.provider_label(),
                        if scrubbed.is_empty() {
                            "rate limited"
                        } else {
                            &scrubbed
                        }
                    )));
                }
                return Err(AppError::AgentError(format!(
                    "{} API error (HTTP {code}): {}",
                    self.provider_label(),
                    if scrubbed.is_empty() {
                        "request failed"
                    } else {
                        &scrubbed
                    }
                )));
            }
            Err(t) => {
                let msg = self.scrub_secret(&t.to_string());
                self.push_stderr(&msg);
                return Err(AppError::AgentError(format!(
                    "{} request failed: {msg}",
                    self.provider_label()
                )));
            }
        };

        let mut reader = BufReader::new(response.into_body().into_reader());
        let mut assistant_reply = String::new();
        let mut line = String::new();
        let mut input_tokens: u64 = 0;
        let mut output_tokens: u64 = 0;
        let mut cancelled = false;

        loop {
            if self.cancel_flag.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            line.clear();
            let read_res = reader.read_line(&mut line);
            if self.cancel_flag.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            match read_res {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    let msg = self.scrub_secret(&e.to_string());
                    self.push_stderr(&msg);
                    return Err(AppError::AgentError(format!(
                        "{} stream interrupted: {msg}",
                        self.provider_label()
                    )));
                }
            }

            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with(':') {
                continue;
            }

            match self.provider {
                Provider::Local => {
                    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
                        let msg = self.scrub_secret(err);
                        return Err(AppError::AgentError(format!("Ollama error: {msg}")));
                    }
                    if let Some(thinking) = val
                        .get("message")
                        .and_then(|m| m.get("thinking"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        self.emit_chunk(min_coalesce_seq, "agent_thought_chunk", thinking);
                    }
                    if let Some(content) = val
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        assistant_reply.push_str(content);
                        self.emit_chunk(min_coalesce_seq, "agent_message_chunk", content);
                    }
                    if val.get("done").and_then(|v| v.as_bool()) == Some(true) {
                        input_tokens = val
                            .get("prompt_eval_count")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(input_tokens);
                        output_tokens = val
                            .get("eval_count")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(output_tokens);
                        break;
                    }
                }
                Provider::OpenRouter | Provider::OpenAiApi => {
                    let Some(data) = trimmed.strip_prefix("data:") else {
                        continue;
                    };
                    let data = data.trim();
                    if data == "[DONE]" {
                        break;
                    }
                    let Ok(val) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };
                    if let Some(err_msg) = val
                        .get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(|m| m.as_str())
                    {
                        let msg = self.scrub_secret(err_msg);
                        return Err(AppError::AgentError(format!(
                            "{} error: {msg}",
                            self.provider_label()
                        )));
                    }
                    if let Some(delta) = val
                        .get("choices")
                        .and_then(|c| c.get(0))
                        .and_then(|c| c.get("delta"))
                    {
                        if let Some(thought) = delta
                            .get("reasoning")
                            .or_else(|| delta.get("reasoning_content"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            self.emit_chunk(min_coalesce_seq, "agent_thought_chunk", thought);
                        }
                        if let Some(content) = delta
                            .get("content")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            assistant_reply.push_str(content);
                            self.emit_chunk(min_coalesce_seq, "agent_message_chunk", content);
                        }
                    }
                    if let Some(usage) = val.get("usage") {
                        input_tokens = usage
                            .get("prompt_tokens")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(input_tokens);
                        output_tokens = usage
                            .get("completion_tokens")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(output_tokens);
                    }
                }
                Provider::AnthropicApi => {
                    let Some(data) = trimmed.strip_prefix("data:") else {
                        continue;
                    };
                    let data = data.trim();
                    let Ok(val) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };
                    let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    match ev_type {
                        "message_start" => {
                            if let Some(u) = val.get("message").and_then(|m| m.get("usage")) {
                                input_tokens = u
                                    .get("input_tokens")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(input_tokens);
                                output_tokens = u
                                    .get("output_tokens")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(output_tokens);
                            }
                        }
                        "content_block_delta" => {
                            if let Some(delta) = val.get("delta") {
                                let dtype =
                                    delta.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                if dtype == "thinking_delta" {
                                    if let Some(thinking) = delta
                                        .get("thinking")
                                        .and_then(|v| v.as_str())
                                        .filter(|s| !s.is_empty())
                                    {
                                        self.emit_chunk(
                                            min_coalesce_seq,
                                            "agent_thought_chunk",
                                            thinking,
                                        );
                                    }
                                } else if dtype == "text_delta" {
                                    if let Some(chunk) = delta
                                        .get("text")
                                        .and_then(|v| v.as_str())
                                        .filter(|s| !s.is_empty())
                                    {
                                        assistant_reply.push_str(chunk);
                                        self.emit_chunk(
                                            min_coalesce_seq,
                                            "agent_message_chunk",
                                            chunk,
                                        );
                                    }
                                }
                            }
                        }
                        "message_delta" => {
                            if let Some(u) = val.get("usage") {
                                output_tokens = u
                                    .get("output_tokens")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(output_tokens);
                            }
                        }
                        "message_stop" => break,
                        "error" => {
                            let err_msg = val
                                .get("error")
                                .and_then(|e| e.get("message"))
                                .and_then(|m| m.as_str())
                                .unwrap_or("Anthropic stream error");
                            let msg = self.scrub_secret(err_msg);
                            return Err(AppError::AgentError(format!(
                                "Anthropic API error: {msg}"
                            )));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        if input_tokens > 0 || output_tokens > 0 {
            self.push_local_event(
                "http/usage",
                json!({
                    "model": active_model,
                    "inputTokens": input_tokens,
                    "outputTokens": output_tokens,
                    "totalTokens": input_tokens.saturating_add(output_tokens),
                }),
            );
        }

        if let Ok(mut guard) = self.messages.lock() {
            guard.push(user_msg);
            if !assistant_reply.is_empty() {
                guard.push(ChatMessage {
                    role: "assistant".to_string(),
                    text: assistant_reply,
                    attachments: Vec::new(),
                });
            }
        }

        if cancelled || self.cancel_flag.load(Ordering::SeqCst) {
            return Ok(json!({ "stopReason": "cancelled" }));
        }
        Ok(json!({ "stopReason": "end_turn" }))
    }

    fn emit_chunk(&self, min_coalesce_seq: u64, kind: &str, text: &str) {
        push_coalesced_event(
            &self.events,
            &self.next_seq,
            min_coalesce_seq,
            "session/update",
            json!({
                "update": {
                    "sessionUpdate": kind,
                    "content": { "type": "text", "text": text }
                }
            }),
            MAX_EVENTS,
        );
    }
}

fn window_chat_history(history: &[ChatMessage], max_messages: u16) -> &[ChatMessage] {
    let limit = max_messages as usize;
    let mut start = if limit == 0 || history.len() <= limit {
        0
    } else {
        history.len() - limit
    };
    // Keep at least the newest user turn and avoid starting on an assistant turn
    // (required by Anthropic Messages API).
    while start < history.len().saturating_sub(1) && history[start].role != "user" {
        start += 1;
    }
    &history[start..]
}

fn parse_ollama_tags(val: &Value) -> Vec<HttpModelInfo> {
    let Some(arr) = val.get("models").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let id = item
                .get("name")
                .or_else(|| item.get("model"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            Some(HttpModelInfo {
                id: id.to_string(),
                name: id.to_string(),
            })
        })
        .collect()
}

fn merge_curated_and_fetched(
    curated: Vec<HttpModelInfo>,
    fetched: Vec<HttpModelInfo>,
) -> Vec<HttpModelInfo> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for m in curated.into_iter().chain(fetched) {
        if seen.insert(m.id.clone()) {
            out.push(m);
        }
    }
    out
}

fn build_ollama_messages(history: &[ChatMessage]) -> Vec<Value> {
    history
        .iter()
        .map(|m| {
            let images: Vec<String> = m
                .attachments
                .iter()
                .filter(|a| a.is_image())
                .map(|a| a.data.clone())
                .collect();
            if images.is_empty() {
                json!({ "role": m.role, "content": m.text })
            } else {
                json!({ "role": m.role, "content": m.text, "images": images })
            }
        })
        .collect()
}

fn build_openai_messages(history: &[ChatMessage]) -> Vec<Value> {
    history
        .iter()
        .map(|m| {
            let images: Vec<&PromptAttachment> =
                m.attachments.iter().filter(|a| a.is_image()).collect();
            if images.is_empty() {
                json!({ "role": m.role, "content": m.text })
            } else {
                let mut parts = vec![json!({ "type": "text", "text": m.text })];
                for img in images {
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": {
                            "url": format!("data:{};base64,{}", img.mime_type, img.data)
                        }
                    }));
                }
                json!({ "role": m.role, "content": parts })
            }
        })
        .collect()
}

fn build_anthropic_messages(history: &[ChatMessage]) -> Vec<Value> {
    history
        .iter()
        .map(|m| {
            if m.attachments.is_empty() {
                json!({ "role": m.role, "content": m.text })
            } else {
                let mut blocks: Vec<Value> = m
                    .attachments
                    .iter()
                    .map(|att| {
                        json!({
                            "type": if att.is_image() { "image" } else { "document" },
                            "source": {
                                "type": "base64",
                                "media_type": att.mime_type,
                                "data": att.data,
                            }
                        })
                    })
                    .collect();
                blocks.push(json!({ "type": "text", "text": m.text }));
                json!({ "role": m.role, "content": blocks })
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    fn read_full_http_request(stream: &mut std::net::TcpStream) -> String {
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let mut header_end: Option<usize> = None;
        let mut content_length: usize = 0;

        loop {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if header_end.is_none() {
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let end = pos + 4;
                    header_end = Some(end);
                    let headers = String::from_utf8_lossy(&raw[..end]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_length = v.trim().parse::<usize>().unwrap_or(0);
                            }
                        }
                    }
                }
            }
            if let Some(end) = header_end {
                if raw.len() >= end + content_length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&raw).to_string()
    }

    fn spawn_mock_http<F>(handler: F) -> (String, thread::JoinHandle<()>)
    where
        F: FnOnce(String, std::net::TcpStream) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let req = read_full_http_request(&mut stream);
            handler(req, stream);
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn ollama_probes_tags_and_streams_ndjson_with_usage() {
        let (tags_url, tags_join) = spawn_mock_http(|req, mut stream| {
            assert!(req.starts_with("GET /api/tags"));
            let body = r#"{"models":[{"name":"qwen2.5-coder:7b"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let probed = probe_ollama_models(&tags_url, Duration::from_secs(2)).expect("probe");
        tags_join.join().unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(probed[0].id, "qwen2.5-coder:7b");

        let (chat_url, chat_join) = spawn_mock_http(|req, mut stream| {
            assert!(req.starts_with("POST /api/chat"));
            let chunks = concat!(
                "{\"message\":{\"role\":\"assistant\",\"thinking\":\"plan \"},\"done\":false}\n",
                "{\"message\":{\"role\":\"assistant\",\"content\":\"Hello \"},\"done\":false}\n",
                "{\"message\":{\"role\":\"assistant\",\"content\":\"world\"},\"done\":true,\"prompt_eval_count\":12,\"eval_count\":8}\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                chunks.len(),
                chunks
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let client = HttpProviderClient::new_for_test(
            Provider::Local,
            chat_url,
            None,
            Some("qwen2.5-coder:7b".into()),
        );
        let res = client
            .prompt("hi", &[], None, Duration::from_secs(3))
            .expect("prompt");
        chat_join.join().unwrap();
        assert_eq!(res["stopReason"], "end_turn");
        let evs = client.events();
        assert!(evs.iter().any(|e| {
            e.method == "session/update"
                && e.payload["update"]["sessionUpdate"] == "agent_thought_chunk"
                && e.payload["update"]["content"]["text"] == "plan "
        }));
        assert!(evs.iter().any(|e| {
            e.method == "session/update"
                && e.payload["update"]["sessionUpdate"] == "agent_message_chunk"
                && e.payload["update"]["content"]["text"] == "Hello world"
        }));
        assert!(evs.iter().any(|e| {
            e.method == "http/usage"
                && e.payload["inputTokens"] == 12
                && e.payload["outputTokens"] == 8
        }));
    }

    #[test]
    fn openrouter_and_openai_stream_sse_and_map_auth_and_rate_limit_without_leaking_keys() {
        let secret = "custom-non-prefixed-test-secret-xyz987";
        let (sse_url, sse_join) = spawn_mock_http(|req, mut stream| {
            // Header names are case-insensitive; ureq 3 sends them in lowercase.
            let req = req.to_ascii_lowercase();
            assert!(req.contains("authorization: bearer custom-non-prefixed-test-secret-xyz987"));
            assert!(req.contains("http-referer:"));
            let body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hi \"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"there\"}}],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":4}}\n\n",
                "data: [DONE]\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let ok_client = HttpProviderClient::new_for_test(
            Provider::OpenRouter,
            sse_url,
            Some(secret.to_string()),
            None,
        );
        let res = ok_client
            .prompt("hello", &[], None, Duration::from_secs(3))
            .expect("sse ok");
        sse_join.join().unwrap();
        assert_eq!(res["stopReason"], "end_turn");
        assert!(ok_client.events().iter().any(|e| {
            e.method == "session/update" && e.payload["update"]["content"]["text"] == "Hi there"
        }));

        // 401 auth error must scrub raw secret and trigger auth-required detection
        let (auth_url, auth_join) = spawn_mock_http(|_, mut stream| {
            let body = r#"{"error":{"message":"bad key custom-non-prefixed-test-secret-xyz987"}}"#;
            let resp = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let auth_client = HttpProviderClient::new_for_test(
            Provider::OpenAiApi,
            auth_url,
            Some(secret.to_string()),
            None,
        );
        let auth_err = auth_client
            .prompt("hello", &[], None, Duration::from_secs(3))
            .expect_err("401 must fail");
        auth_join.join().unwrap();
        let err_msg = auth_err.to_string();
        assert!(err_msg.to_ascii_lowercase().contains("auth"));
        assert!(!err_msg.contains(secret));
        assert!(!auth_client.stderr_snapshot().contains(secret));

        // 429 rate limit
        let (rl_url, rl_join) = spawn_mock_http(|_, mut stream| {
            let body = r#"{"error":{"message":"rate limit hit"}}"#;
            let resp = format!(
                "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let rl_client = HttpProviderClient::new_for_test(
            Provider::OpenAiApi,
            rl_url,
            Some(secret.to_string()),
            None,
        );
        let rl_err = rl_client
            .prompt("hello", &[], None, Duration::from_secs(3))
            .expect_err("429 must fail");
        rl_join.join().unwrap();
        assert!(rl_err.to_string().contains("429"));
    }

    #[test]
    fn anthropic_streams_thinking_text_and_usage_and_supports_midstream_cancel() {
        let (ant_url, ant_join) = spawn_mock_http(|req, mut stream| {
            assert!(req.contains("x-api-key: ant-secret-key"));
            assert!(req.contains("anthropic-version: 2023-06-01"));
            let body = concat!(
                "event: message_start\n",
                "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":15,\"output_tokens\":1}}}\n\n",
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"think\"}}\n\n",
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Done.\"}}\n\n",
                "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":7}}\n\n",
                "data: {\"type\":\"message_stop\"}\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let client = HttpProviderClient::new_for_test(
            Provider::AnthropicApi,
            ant_url,
            Some("ant-secret-key".into()),
            None,
        );
        let res = client
            .prompt("go", &[], None, Duration::from_secs(3))
            .expect("anthropic stream");
        ant_join.join().unwrap();
        assert_eq!(res["stopReason"], "end_turn");
        let evs = client.events();
        assert!(evs.iter().any(|e| {
            e.method == "session/update"
                && e.payload["update"]["sessionUpdate"] == "agent_thought_chunk"
                && e.payload["update"]["content"]["text"] == "think"
        }));
        assert!(evs.iter().any(|e| {
            e.method == "session/update"
                && e.payload["update"]["sessionUpdate"] == "agent_message_chunk"
                && e.payload["update"]["content"]["text"] == "Done."
        }));
        assert!(evs.iter().any(|e| {
            e.method == "http/usage"
                && e.payload["inputTokens"] == 15
                && e.payload["outputTokens"] == 7
        }));

        // Mid-stream cancellation test
        let (slow_url, slow_join) = spawn_mock_http(|_, mut stream| {
            let hdr =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            stream.write_all(hdr.as_bytes()).unwrap();
            let _ =
                stream.write_all(b"data: {\"message\":{\"content\":\"part1\"},\"done\":false}\n");
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(250));
            let _ =
                stream.write_all(b"data: {\"message\":{\"content\":\"part2\"},\"done\":true}\n");
        });
        let cancel_client = Arc::new(HttpProviderClient::new_for_test(
            Provider::Local,
            slow_url,
            None,
            Some("llama3.2".into()),
        ));
        let runner = Arc::clone(&cancel_client);
        let handle = thread::spawn(move || runner.prompt("hi", &[], None, Duration::from_secs(3)));
        thread::sleep(Duration::from_millis(80));
        cancel_client.cancel();
        let cancelled = handle.join().unwrap().expect("cancel returns cleanly");
        slow_join.join().unwrap();
        assert_eq!(cancelled["stopReason"], "cancelled");
    }

    #[test]
    fn window_chat_history_keeps_user_turn_boundary_and_latest_message() {
        let msgs: Vec<ChatMessage> = (0..6)
            .map(|i| ChatMessage {
                role: if i % 2 == 0 { "user" } else { "assistant" }.to_string(),
                text: format!("m{i}"),
                attachments: Vec::new(),
            })
            .collect();
        // Tail 3 starts at index 3 (assistant), so it advances to index 4 (user)
        let w = window_chat_history(&msgs, 3);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].role, "user");
        assert_eq!(w[0].text, "m4");
        assert_eq!(w[1].text, "m5");

        // Zero means unlimited
        assert_eq!(window_chat_history(&msgs, 0).len(), 6);
    }

    #[test]
    fn http_workflow_injects_system_prompt_and_truncates_history() {
        let (ant_url, ant_join) = spawn_mock_http(|req, mut stream| {
            let body_part = req.split("\r\n\r\n").nth(1).unwrap_or("");
            let json_body: Value = serde_json::from_str(body_part).expect("valid json body");
            assert_eq!(json_body["system"], CONCISE_HTTP_SYSTEM_PROMPT);
            let msgs = json_body["messages"].as_array().unwrap();
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0]["role"], "user");
            assert_eq!(msgs[0]["content"], "latest question");

            let resp_body = concat!(
                "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n",
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Ok\"}}\n\n",
                "data: {\"type\":\"message_stop\"}\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let client = HttpProviderClient::new_for_test(
            Provider::AnthropicApi,
            ant_url,
            Some("ant-test-key".into()),
            None,
        );
        // Seed prior user/assistant history + latest user turn (5 messages total)
        if let Ok(mut guard) = client.messages.lock() {
            for (role, txt) in [
                ("user", "u1"),
                ("assistant", "a1"),
                ("user", "u2"),
                ("assistant", "a2"),
            ] {
                guard.push(ChatMessage {
                    role: role.to_string(),
                    text: txt.to_string(),
                    attachments: Vec::new(),
                });
            }
        }
        let wf = AgentWorkflowConfig {
            http_max_history_messages: 2,
            http_concise_system_prompt: true,
            ..AgentWorkflowConfig::default()
        };
        let res = client
            .prompt_with_workflow("latest question", &[], None, &wf, Duration::from_secs(3))
            .expect("anthropic windowed ok");
        ant_join.join().unwrap();
        assert_eq!(res["stopReason"], "end_turn");
    }
}
