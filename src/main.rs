use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
#[cfg(not(test))]
use std::path::PathBuf;
#[cfg(not(test))]
use std::thread;
#[cfg(not(test))]
use std::time::Duration;

const MODULE_ID: &str = "chat2hand";
const MODULE_VERSION: &str = "0.2.3";
const MODULE_API_VERSION: u32 = 2;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_TEXT_CHARS: usize = 400_000;
const MAX_SHELL_COMMAND_CHARS: usize = 56_000;
const MAX_FILE_JOB_JSON_CHARS: usize = 360_000;
const CONTINUOUS_JOB_BURST_LIMIT: u32 = 6;
const CONTINUOUS_JOB_COOLDOWN_SECS: u64 = 10;
const THROTTLE_STATE_FILE: &str = ".chat2hand-throttle-state.json";
#[cfg(not(test))]
const PROVIDER_RETRY_STATE_FILE: &str = ".chat2hand-provider-retry-state.json";
const PROVIDER_RETRY_ROUND_SECS: u64 = 10;
const PROVIDER_RETRY_SAFETY_SECS: u64 = 10;
const MAX_PROVIDER_RETRIES: u32 = 3;
const PROVIDER_RETRY_NUDGE: &str = "The provider retry delay has elapsed. Resume the interrupted task from the current state. Reuse work already completed, continue with the next necessary step, and do not repeat completed work.";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModuleHello<'a> {
    #[serde(rename = "type")]
    message_type: &'static str,
    module_id: &'a str,
    api_version: u32,
    module_version: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostReady {
    #[serde(rename = "type")]
    message_type: String,
    module_id: String,
    api_version: u32,
    #[serde(default)]
    granted_permissions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostRequest {
    #[serde(rename = "type")]
    message_type: String,
    request_id: u64,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModuleResponse {
    #[serde(rename = "type")]
    message_type: &'static str,
    request_id: u64,
    ok: bool,
    result: Value,
    error: String,
}

fn write_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> Result<(), String> {
    let payload = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err("Chat2Hand IPC frame exceeds limit".to_string());
    }
    writer
        .write_all(&(payload.len() as u32).to_le_bytes())
        .map_err(|error| error.to_string())?;
    writer.write_all(&payload).map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())
}

fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut length = [0u8; 4];
    match reader.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME_BYTES {
        return Err(format!("invalid Chat2Hand IPC frame length: {length}"));
    }
    let mut payload = vec![0u8; length];
    reader
        .read_exact(&mut payload)
        .map_err(|error| error.to_string())?;
    Ok(Some(payload))
}

fn has_permission(ready: &HostReady, permission: &str) -> bool {
    ready
        .granted_permissions
        .iter()
        .any(|granted| granted == permission)
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JobThrottleState {
    #[serde(default)]
    conversation_counts: HashMap<String, u32>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderRetryState {
    #[serde(default)]
    conversation_counts: HashMap<String, u32>,
}

impl ProviderRetryState {
    fn reset(&mut self, conversation_id: &str) {
        self.conversation_counts.remove(conversation_id);
    }

    fn record_retry(&mut self, conversation_id: &str) -> u32 {
        let count = self
            .conversation_counts
            .entry(conversation_id.to_string())
            .or_insert(0);
        *count = count.saturating_add(1);
        *count
    }

    #[cfg(test)]
    fn count(&self, conversation_id: &str) -> u32 {
        self.conversation_counts
            .get(conversation_id)
            .copied()
            .unwrap_or(0)
    }
}

impl JobThrottleState {
    fn reset(&mut self, conversation_id: &str) {
        self.conversation_counts.remove(conversation_id);
    }

    fn record_job(&mut self, conversation_id: &str) -> bool {
        let count = self
            .conversation_counts
            .entry(conversation_id.to_string())
            .or_insert(0);

        if *count >= CONTINUOUS_JOB_BURST_LIMIT {
            *count = 1;
            true
        } else {
            *count += 1;
            false
        }
    }

    #[cfg(test)]
    fn count(&self, conversation_id: &str) -> u32 {
        self.conversation_counts
            .get(conversation_id)
            .copied()
            .unwrap_or(0)
    }
}

#[cfg(not(test))]
fn conversation_id(params: &Value) -> Option<&str> {
    params
        .get("conversationId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[cfg(not(test))]
fn throttle_state_path() -> Result<PathBuf, String> {
    std::env::current_dir()
        .map(|directory| directory.join(THROTTLE_STATE_FILE))
        .map_err(|error| format!("cannot locate Chat2Hand throttle state directory: {error}"))
}

#[cfg(not(test))]
fn load_throttle_state() -> Result<JobThrottleState, String> {
    let path = throttle_state_path()?;
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(JobThrottleState::default())
        }
        Err(error) => {
            return Err(format!(
                "cannot read Chat2Hand throttle state {}: {error}",
                path.display()
            ))
        }
    };

    match serde_json::from_str(&raw) {
        Ok(state) => Ok(state),
        Err(_) => {
            let _ = fs::remove_file(&path);
            Ok(JobThrottleState::default())
        }
    }
}

#[cfg(not(test))]
fn save_throttle_state(state: &JobThrottleState) -> Result<(), String> {
    let path = throttle_state_path()?;
    if state.conversation_counts.is_empty() {
        match fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(format!(
                    "cannot clear Chat2Hand throttle state {}: {error}",
                    path.display()
                ))
            }
        }
    }

    let payload = serde_json::to_vec(state)
        .map_err(|error| format!("cannot serialize Chat2Hand throttle state: {error}"))?;
    fs::write(&path, payload).map_err(|error| {
        format!(
            "cannot write Chat2Hand throttle state {}: {error}",
            path.display()
        )
    })
}

#[cfg(not(test))]
fn reset_job_burst(params: &Value) -> Result<(), String> {
    let Some(conversation_id) = conversation_id(params) else {
        return Ok(());
    };
    let mut state = load_throttle_state()?;
    if state.conversation_counts.contains_key(conversation_id) {
        state.reset(conversation_id);
        save_throttle_state(&state)?;
    }
    Ok(())
}

#[cfg(test)]
fn reset_job_burst(_params: &Value) -> Result<(), String> {
    Ok(())
}

#[cfg(not(test))]
fn apply_job_throttle(params: &Value) -> Result<(), String> {
    let Some(conversation_id) = conversation_id(params) else {
        return Ok(());
    };
    let mut state = load_throttle_state()?;
    let cooldown = state.record_job(conversation_id);
    save_throttle_state(&state)?;
    if cooldown {
        thread::sleep(Duration::from_secs(CONTINUOUS_JOB_COOLDOWN_SECS));
    }
    Ok(())
}

#[cfg(test)]
fn apply_job_throttle(_params: &Value) -> Result<(), String> {
    Ok(())
}

fn provider_retry_seconds(message: &str) -> Option<f64> {
    if !message.contains("429") {
        return None;
    }
    let marker = "Please retry in ";
    let start = message.find(marker)? + marker.len();
    let value = message[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect::<String>();
    if value.is_empty() {
        return None;
    }
    let seconds = value.parse::<f64>().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some(seconds)
}

fn provider_retry_delay_secs(message: &str) -> Option<u64> {
    let requested = provider_retry_seconds(message)?;
    let rounded = (requested / PROVIDER_RETRY_ROUND_SECS as f64).ceil()
        * PROVIDER_RETRY_ROUND_SECS as f64;
    Some((rounded as u64).saturating_add(PROVIDER_RETRY_SAFETY_SECS))
}

#[cfg(not(test))]
fn provider_retry_state_path() -> Result<PathBuf, String> {
    std::env::current_dir()
        .map(|directory| directory.join(PROVIDER_RETRY_STATE_FILE))
        .map_err(|error| format!("cannot locate Chat2Hand provider retry state directory: {error}"))
}

#[cfg(not(test))]
fn load_provider_retry_state() -> Result<ProviderRetryState, String> {
    let path = provider_retry_state_path()?;
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(ProviderRetryState::default())
        }
        Err(error) => {
            return Err(format!(
                "cannot read Chat2Hand provider retry state {}: {error}",
                path.display()
            ))
        }
    };
    match serde_json::from_str(&raw) {
        Ok(state) => Ok(state),
        Err(_) => {
            let _ = fs::remove_file(&path);
            Ok(ProviderRetryState::default())
        }
    }
}

#[cfg(not(test))]
fn save_provider_retry_state(state: &ProviderRetryState) -> Result<(), String> {
    let path = provider_retry_state_path()?;
    if state.conversation_counts.is_empty() {
        match fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(format!(
                    "cannot clear Chat2Hand provider retry state {}: {error}",
                    path.display()
                ))
            }
        }
    }
    let payload = serde_json::to_vec(state)
        .map_err(|error| format!("cannot serialize Chat2Hand provider retry state: {error}"))?;
    fs::write(&path, payload).map_err(|error| {
        format!(
            "cannot write Chat2Hand provider retry state {}: {error}",
            path.display()
        )
    })
}

#[cfg(not(test))]
fn reset_provider_retry(params: &Value) -> Result<(), String> {
    let Some(conversation_id) = conversation_id(params) else {
        return Ok(());
    };
    let mut state = load_provider_retry_state()?;
    if state.conversation_counts.contains_key(conversation_id) {
        state.reset(conversation_id);
        save_provider_retry_state(&state)?;
    }
    Ok(())
}

#[cfg(test)]
fn reset_provider_retry(_params: &Value) -> Result<(), String> {
    Ok(())
}

#[cfg(not(test))]
fn record_provider_retry(params: &Value) -> Result<u32, String> {
    let conversation_id = conversation_id(params)
        .ok_or_else(|| "provider error did not include a conversation id".to_string())?;
    let mut state = load_provider_retry_state()?;
    let count = state.record_retry(conversation_id);
    save_provider_retry_state(&state)?;
    Ok(count)
}

#[cfg(test)]
fn record_provider_retry(_params: &Value) -> Result<u32, String> {
    Ok(1)
}

fn provider_error(params: &Value, ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.errors.inspect") {
        return Err("Chat2Hand requires provider.errors.inspect".to_string());
    }
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(delay_secs) = provider_retry_delay_secs(message) else {
        return Ok(json!({"handled":false}));
    };
    if !has_permission(ready, "turn.defer") || !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand provider retry permissions are unavailable".to_string());
    }
    let retry = record_provider_retry(params)?;
    if retry > MAX_PROVIDER_RETRIES {
        return Ok(json!({"handled":false}));
    }
    Ok(json!({
        "handled":true,
        "deferMs":delay_secs.saturating_mul(1000),
        "continuationToken":format!("provider-retry:{retry}"),
        "statusText":format!("Provider rate limited — resuming in {delay_secs}s…")
    }))
}

fn deferred_turn(params: &Value, ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "turn.defer") || !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand deferred continuation permissions are unavailable".to_string());
    }
    let token = params
        .get("continuationToken")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !token.starts_with("provider-retry:") {
        return Ok(json!({"continueProvider":false}));
    }
    Ok(json!({
        "continueProvider":true,
        "continuationText":PROVIDER_RETRY_NUDGE
    }))
}

fn job_trace_label(job_request: &Value) -> String {
    match job_request.get("kind").and_then(Value::as_str) {
        Some("shell") => "!job shell".to_string(),
        Some("file") => {
            let operation = job_request
                .get("operation")
                .and_then(Value::as_str);
            match operation {
                Some(value)
                    if matches!(
                        value,
                        "exists" | "list" | "read" | "mkdir" | "write" | "append" | "patch"
                    ) =>
                {
                    format!("!job file {value}")
                }
                _ => "!job file".to_string(),
            }
        }
        Some("memory") => {
            let operation = job_request
                .get("operation")
                .and_then(Value::as_str);
            match operation {
                Some(value) if matches!(value, "save" | "get" | "search" | "history") => {
                    format!("!job memory {value}")
                }
                _ => "!job memory".to_string(),
            }
        }
        Some("date") => "!job date".to_string(),
        Some("time") => "!job time".to_string(),
        _ => "!job".to_string(),
    }
}

fn attach_job_trace_label(mut job_request: Value) -> Value {
    let label = job_trace_label(&job_request);
    if let Some(object) = job_request.as_object_mut() {
        object.insert("traceLabel".to_string(), json!(label));
    }
    job_request
}

fn throttled_job_response(params: &Value, job_request: Value) -> Result<Value, String> {
    apply_job_throttle(params)?;
    Ok(json!({
        "suppress":true,
        "jobRequest":attach_job_trace_label(job_request)
    }))
}

#[cfg(windows)]
fn discovery_command() -> &'static str {
    r#"$ErrorActionPreference='SilentlyContinue'; $arch=[System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString(); if($arch -eq 'X64'){$arch='x86_64'}elseif($arch -eq 'Arm64'){$arch='aarch64'}else{$arch=$arch.ToLowerInvariant()}; Write-Output ('ARCH='+$arch); Write-Output ('WORKDIR='+(Get-Location).Path); Write-Output ('HOME='+$env:USERPROFILE); Write-Output ('TEMP='+([IO.Path]::GetTempPath().TrimEnd('\'))); Write-Output ('HOSTNAME='+$env:COMPUTERNAME); $checks=@(@{Name='cargo';Args=@('--version')},@{Name='curl';Args=@('--version')},@{Name='dotnet';Args=@('--version')},@{Name='ffmpeg';Args=@('-version')},@{Name='git';Args=@('--version')},@{Name='node';Args=@('--version')},@{Name='npm';Args=@('--version')},@{Name='npx';Args=@('--version')},@{Name='powershell';Args=@('-NoLogo','-NoProfile','-Command','$PSVersionTable.PSVersion.ToString()')},@{Name='pwsh';Args=@('--version')},@{Name='python';Args=@('--version')},@{Name='py';Args=@('--version')},@{Name='rustc';Args=@('--version')},@{Name='ssh';Args=@('-V')},@{Name='tar';Args=@('--version')},@{Name='winget';Args=@('--version')}); foreach($check in $checks){$cmd=Get-Command -Name $check.Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1; if($null -ne $cmd){$global:LASTEXITCODE=$null; & $cmd.Source @($check.Args) *> $null; if($LASTEXITCODE -eq 0){Write-Output ('TOOL='+$cmd.Name)}}}"#
}

#[cfg(not(windows))]
fn discovery_command() -> &'static str {
    r#"printf 'ARCH=%s\n' "$(uname -m 2>/dev/null)"; printf 'WORKDIR=%s\n' "$(pwd)"; printf 'HOME=%s\n' "${HOME:-}"; printf 'TEMP=%s\n' "${TMPDIR:-/tmp}"; printf 'HOSTNAME=%s\n' "$(hostname 2>/dev/null)"; for spec in 'cargo --version' 'curl --version' 'dotnet --version' 'ffmpeg -version' 'git --version' 'node --version' 'npm --version' 'npx --version' 'python --version' 'python3 --version' 'rustc --version' 'ssh -V' 'tar --version'; do set -- $spec; cmd="$1"; shift; if command -v "$cmd" >/dev/null 2>&1 && "$cmd" "$@" >/dev/null 2>&1; then printf 'TOOL=%s\n' "$cmd"; fi; done"#
}

fn discovered_environment_bootstrap(job_result: &Value) -> String {
    let platform = job_result
        .get("platform")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let shell = job_result
        .get("shell")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let stdout = job_result
        .get("stdout")
        .and_then(Value::as_str)
        .unwrap_or("");

    let mut architecture = String::new();
    let mut working_directory = String::new();
    let mut home_directory = String::new();
    let mut temp_directory = String::new();
    let mut hostname = String::new();
    let mut tools = Vec::new();

    for line in stdout.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "ARCH" => architecture = value.to_string(),
            "WORKDIR" => working_directory = value.to_string(),
            "HOME" => home_directory = value.to_string(),
            "TEMP" => temp_directory = value.to_string(),
            "HOSTNAME" => hostname = value.to_string(),
            "TOOL" if !value.is_empty() => tools.push(value.to_string()),
            _ => {}
        }
    }

    tools.sort_by_key(|value| value.to_ascii_lowercase());
    tools.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    tools.truncate(64);

    let show = |value: &str| {
        if value.trim().is_empty() {
            "unknown".to_string()
        } else {
            value.trim().to_string()
        }
    };
    let os = match platform {
        "windows" => "Windows",
        "unix" => "Unix",
        other => other,
    };
    let path_separator = if platform == "windows" { "\\" } else { "/" };
    let tool_text = if tools.is_empty() {
        "- No common command-line tools were verified during bootstrap.".to_string()
    } else {
        tools
            .iter()
            .map(|tool| format!("- {tool}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    format!(
        "Current host environment discovered by Chat2Hand:\n- Platform: {}\n- OS: {}\n- Architecture: {}\n- Shell: {}\n- Working directory: {}\n- Home directory: {}\n- Temp directory: {}\n- Path separator: {}\n- Hostname: {}\n\nVerified command-line tools discovered by Chat2Hand:\n{}\n\nThis verified tool list is informative, not exhaustive. You are not limited to these commands. When a task calls for something else, discover and use other commands available in the current shell environment as needed. If availability is uncertain, check first rather than assuming.",
        show(platform),
        show(os),
        show(&architecture),
        show(shell),
        show(&working_directory),
        show(&home_directory),
        show(&temp_directory),
        path_separator,
        show(&hostname),
        tool_text,
    )
}

fn load_bootstrap(job_result: &Value) -> Result<String, String> {
    let raw = fs::read_to_string("bootstrap.md")
        .map_err(|error| format!("cannot read Chat2Hand bootstrap: {error}"))?;
    let text = raw.trim();
    if text.is_empty() {
        return Err("Chat2Hand bootstrap is empty or too large".to_string());
    }
    let combined = format!("{text}\n\n{}", discovered_environment_bootstrap(job_result));
    if combined.chars().count() > MAX_TEXT_CHARS {
        return Err("Chat2Hand bootstrap is empty or too large".to_string());
    }
    Ok(combined)
}

fn before_send(params: &Value, ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "messages.inspect") {
        return Err("Chat2Hand requires messages.inspect".to_string());
    }

    reset_job_burst(params)?;
    reset_provider_retry(params)?;

    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("");

    if text == "!chat2hand" {
        if !has_permission(ready, "messages.transform") {
            return Err("Chat2Hand requires messages.transform".to_string());
        }
        if !has_permission(ready, "jobs.execute") {
            return Err("Chat2Hand requires jobs.execute".to_string());
        }
        if let Some(job_result) = params.get("jobResult") {
            return Ok(json!({"text":load_bootstrap(job_result)?}));
        }
        return Ok(json!({
            "jobRequest":{
                "kind":"shell",
                "command":discovery_command(),
                "traceLabel":"!job shell"
            }
        }));
    }

    Ok(json!({"text":text}))
}

fn malformed_tool_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover malformed tool output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous response contained malformed Chat2Hand control traffic. Do not expose or explain the control command. Retry now. If a tool is needed, respond with exactly one valid, single-line !job command and nothing else. If no tool is needed, answer naturally without any !job text."
    }))
}

fn multiline_tool_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover multiline tool output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous !job command was rejected because it contained literal CR/LF newlines. The entire Chat2Hand control response must be one physical line. Do not use PowerShell here-strings (@' ... '@ or @\" ... \"@) inside !job responses. For multiline file content, use one single-line command such as [System.IO.File]::WriteAllText('C:\\path\\file.txt', ('line 1','line 2','line 3' -join [Environment]::NewLine)) or another single-line-safe encoding/decoding method. Retry the same intended operation now with exactly one valid single-line !job command and nothing else."
    }))
}


fn mixed_tool_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover mixed tool output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous response combined natural-language prose with a standalone Chat2Hand !job command. The command was not executed. Do not expose or explain the control command. If the tool call is still needed, retry now with exactly one valid, single-line !job command and nothing else. If no tool is needed, answer naturally without any !job control line."
    }))
}

fn has_single_raw_embedded_job_line(text: &str) -> bool {
    let mut in_fence = false;
    let mut raw_job_lines = 0u32;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || line.len() != line.trim_start().len() {
            continue;
        }

        let candidate = line.trim_end();
        if candidate == "!job" || candidate.starts_with("!job ") {
            raw_job_lines += 1;
        }
    }

    raw_job_lines == 1
}

fn quoted_shell_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover quoted shell output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous !job shell command wrapped the entire shell program in quotes, so PowerShell may treat it as a string instead of executing it. Retry the same operation with raw shell text after !job shell and no outer command-wide quotes. Do not wrap the command in powershell -Command unless launching a nested shell is genuinely required. Respond with exactly one corrected single-line !job command and nothing else."
    }))
}

fn malformed_file_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover malformed file output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous native file job was malformed and was not executed. Use exactly: !job file <operation> <single-line JSON object>. Supported operations are exists, list, read, mkdir, write, append, and patch. The JSON must contain path; write/append also require content; patch requires old and new and may include all:true. Escape JSON backslashes and quotes normally. Do not use shell quoting around the whole command. Retry now with exactly one valid single-line !job command and nothing else."
    }))
}

fn oversized_file_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover oversized file output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous native file job was too large and was not executed. Keep the JSON payload below 360000 characters. For a large file, use !job file write for the first chunk followed by !job file append for additional chunks, then verify with !job file read or another appropriate check. Retry with exactly one smaller valid single-line !job command and nothing else."
    }))
}

fn parse_file_job(
    params: &Value,
    ready: &HostReady,
    operation: &str,
    raw_json: &str,
) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") || !has_permission(ready, "jobs.execute") {
        return Err("Chat2Hand file job permissions are unavailable".to_string());
    }

    let needs_read = matches!(operation, "exists" | "list" | "read" | "patch");
    let needs_write = matches!(operation, "mkdir" | "write" | "append" | "patch");
    if needs_read && !has_permission(ready, "files.read") {
        return Err("Chat2Hand requires files.read".to_string());
    }
    if needs_write && !has_permission(ready, "files.write") {
        return Err("Chat2Hand requires files.write".to_string());
    }
    if !needs_read && !needs_write {
        return malformed_file_retry(ready);
    }

    if raw_json.chars().count() > MAX_FILE_JOB_JSON_CHARS {
        return oversized_file_retry(ready);
    }
    let mut payload: Value = match serde_json::from_str(raw_json) {
        Ok(Value::Object(map)) => Value::Object(map),
        _ => return malformed_file_retry(ready),
    };
    let Some(path) = payload.get("path").and_then(Value::as_str) else {
        return malformed_file_retry(ready);
    };
    if path.trim().is_empty() {
        return malformed_file_retry(ready);
    }
    if matches!(operation, "write" | "append")
        && payload.get("content").and_then(Value::as_str).is_none()
    {
        return malformed_file_retry(ready);
    }
    if operation == "patch"
        && (payload.get("old").and_then(Value::as_str).is_none()
            || payload.get("new").and_then(Value::as_str).is_none())
    {
        return malformed_file_retry(ready);
    }
    payload["kind"] = json!("file");
    payload["operation"] = json!(operation);
    throttled_job_response(params, payload)
}

fn oversized_shell_retry(ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "provider.continue") {
        return Err("Chat2Hand requires provider.continue to recover oversized shell output".to_string());
    }
    Ok(json!({
        "suppress":true,
        "continuationText":"Your previous !job shell command was too large for the Marielle shell-job contract and was not executed. Continue the same task, but split the work into smaller sequential shell jobs. Keep each !job shell command comfortably below 56000 characters. For multi-file projects, create or update one file at a time. For a large single file, write it in several ordered chunks using safe append operations or another compact single-line encoding approach, verifying the file when practical. Do not repeat the oversized command. Respond now with exactly one smaller valid single-line !job command and nothing else."
    }))
}

fn before_response_commit(params: &Value, ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "responses.intercept") {
        return Err("Chat2Hand requires responses.intercept".to_string());
    }
    reset_provider_retry(params)?;

    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();

    let is_control_response = text == "!job" || text.starts_with("!job ");
    if !is_control_response {
        if has_single_raw_embedded_job_line(text) {
            return mixed_tool_retry(ready);
        }
        reset_job_burst(params)?;
        return Ok(json!({"suppress":false}));
    }

    if text.contains('\n') || text.contains('\r') {
        return multiline_tool_retry(ready);
    }

    let simple_job = match text {
        "!job date" => Some(json!({"kind":"date"})),
        "!job time" => Some(json!({"kind":"time"})),
        _ => None,
    };

    if let Some(job_request) = simple_job {
        if !has_permission(ready, "provider.continue") {
            return Err("Chat2Hand requires provider.continue".to_string());
        }
        if !has_permission(ready, "jobs.execute") {
            return Err("Chat2Hand requires jobs.execute".to_string());
        }
        return throttled_job_response(params, job_request);
    }

    if let Some(rest) = text.strip_prefix("!job memory save ") {
        if !has_permission(ready, "provider.continue")
            || !has_permission(ready, "jobs.execute")
            || !has_permission(ready, "memory.write")
        {
            return Err("Chat2Hand memory save permissions are unavailable".to_string());
        }
        let mut parts = rest.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or("").trim();
        let value = parts.next().unwrap_or("").trim();
        if key.is_empty() || value.is_empty() {
            return malformed_tool_retry(ready);
        }
        return throttled_job_response(
            params,
            json!({"kind":"memory","operation":"save","key":key,"value":value}),
        );
    }

    if let Some(key) = text.strip_prefix("!job memory get ") {
        if !has_permission(ready, "provider.continue")
            || !has_permission(ready, "jobs.execute")
            || !has_permission(ready, "memory.read")
        {
            return Err("Chat2Hand memory read permissions are unavailable".to_string());
        }
        let key = key.trim();
        if key.is_empty() {
            return malformed_tool_retry(ready);
        }
        return throttled_job_response(
            params,
            json!({"kind":"memory","operation":"get","key":key}),
        );
    }

    if let Some(query) = text.strip_prefix("!job memory search ") {
        if !has_permission(ready, "provider.continue")
            || !has_permission(ready, "jobs.execute")
            || !has_permission(ready, "memory.read")
        {
            return Err("Chat2Hand memory read permissions are unavailable".to_string());
        }
        let query = query.trim();
        if query.is_empty() {
            return malformed_tool_retry(ready);
        }
        return throttled_job_response(
            params,
            json!({"kind":"memory","operation":"search","query":query}),
        );
    }

    if let Some(key) = text.strip_prefix("!job memory history ") {
        if !has_permission(ready, "provider.continue")
            || !has_permission(ready, "jobs.execute")
            || !has_permission(ready, "memory.read")
        {
            return Err("Chat2Hand memory read permissions are unavailable".to_string());
        }
        let key = key.trim();
        if key.is_empty() {
            return malformed_tool_retry(ready);
        }
        return throttled_job_response(
            params,
            json!({"kind":"memory","operation":"history","key":key}),
        );
    }

    if let Some(rest) = text.strip_prefix("!job file ") {
        let mut parts = rest.splitn(2, char::is_whitespace);
        let operation = parts.next().unwrap_or("").trim();
        let raw_json = parts.next().unwrap_or("").trim();
        if operation.is_empty() || raw_json.is_empty() {
            return malformed_file_retry(ready);
        }
        return parse_file_job(params, ready, operation, raw_json);
    }

    if let Some(command) = text.strip_prefix("!job shell ") {
        if !has_permission(ready, "provider.continue")
            || !has_permission(ready, "jobs.execute")
        {
            return Err("Chat2Hand shell permissions are unavailable".to_string());
        }
        let command = command.trim();
        if command.is_empty() {
            return malformed_tool_retry(ready);
        }
        if command.len() >= 2
            && ((command.starts_with('"') && command.ends_with('"'))
                || (command.starts_with('\'') && command.ends_with('\'')))
        {
            return quoted_shell_retry(ready);
        }
        if command.chars().count() > MAX_SHELL_COMMAND_CHARS {
            return oversized_shell_retry(ready);
        }
        return throttled_job_response(
            params,
            json!({"kind":"shell","command":command}),
        );
    }

    malformed_tool_retry(ready)
}


fn dispatch(request: &HostRequest, ready: &HostReady) -> Result<Value, String> {
    match request.method.as_str() {
        "messages.before_send" => before_send(&request.params, ready),
        "responses.before_commit" => before_response_commit(&request.params, ready),
        "provider.error" => provider_error(&request.params, ready),
        "turn.deferred" => deferred_turn(&request.params, ready),
        method => Err(format!("unsupported Chat2Hand method: {method}")),
    }
}

fn run() -> Result<(), String> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();

    write_frame(
        &mut stdout,
        &ModuleHello {
            message_type: "module.hello",
            module_id: MODULE_ID,
            api_version: MODULE_API_VERSION,
            module_version: MODULE_VERSION,
        },
    )?;

    let ready_payload = read_frame(&mut stdin)?
        .ok_or_else(|| "Marielle closed IPC before host.ready".to_string())?;
    let ready: HostReady =
        serde_json::from_slice(&ready_payload).map_err(|error| format!("invalid host.ready: {error}"))?;
    if ready.message_type != "host.ready"
        || ready.module_id != MODULE_ID
        || ready.api_version != MODULE_API_VERSION
    {
        return Err("Marielle rejected Chat2Hand Module API startup contract".to_string());
    }

    let request_payload = read_frame(&mut stdin)?
        .ok_or_else(|| "Marielle closed IPC before host.request".to_string())?;
    let request: HostRequest = serde_json::from_slice(&request_payload)
        .map_err(|error| format!("invalid host.request: {error}"))?;
    if request.message_type != "host.request" {
        return Err(format!(
            "unexpected Chat2Hand IPC message type: {}",
            request.message_type
        ));
    }

    let (ok, result, error) = match dispatch(&request, &ready) {
        Ok(result) => (true, result, String::new()),
        Err(error) => (false, Value::Null, error),
    };

    write_frame(
        &mut stdout,
        &ModuleResponse {
            message_type: "module.response",
            request_id: request.request_id,
            ok,
            result,
            error,
        },
    )
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Chat2Hand module failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> HostReady {
        HostReady {
            message_type: "host.ready".to_string(),
            module_id: MODULE_ID.to_string(),
            api_version: MODULE_API_VERSION,
            granted_permissions: vec![
                "messages.inspect".to_string(),
                "messages.transform".to_string(),
                "responses.intercept".to_string(),
                "provider.continue".to_string(),
                "provider.errors.inspect".to_string(),
                "turn.defer".to_string(),
                "jobs.execute".to_string(),
                "memory.read".to_string(),
                "memory.write".to_string(),
                "files.read".to_string(),
                "files.write".to_string(),
            ],
        }
    }

    #[test]
    fn version_matches_manifest() {
        let manifest: Value =
            serde_json::from_str(include_str!("../module.json")).expect("parse module.json");
        assert_eq!(manifest["id"], MODULE_ID);
        assert_eq!(manifest["version"], MODULE_VERSION);
        assert_eq!(manifest["apiVersion"], MODULE_API_VERSION);
    }

    #[test]
    fn ordinary_messages_pass_through() {
        let result = before_send(&json!({"text":"hello"}), &ready()).unwrap();
        assert_eq!(result["text"], "hello");
    }

    #[test]
    fn chat2hand_command_loads_bootstrap() {
        let raw = include_str!("../bootstrap.md").trim();
        assert!(!raw.is_empty());
        assert!(raw.contains("Chat2Hand module loaded!"));
    }

    #[test]
    fn chat2hand_bootstrap_requests_its_own_environment_discovery() {
        let result = before_send(&json!({"text":"!chat2hand"}), &ready()).unwrap();
        assert_eq!(result["jobRequest"]["kind"], "shell");
        assert_eq!(result["jobRequest"]["traceLabel"], "!job shell");
        let command = result["jobRequest"]["command"].as_str().unwrap();
        assert!(!command.is_empty());
    }

    #[test]
    fn chat2hand_bootstrap_includes_discovered_environment() {
        let job_result = json!({
            "kind":"shell",
            "platform":"windows",
            "shell":"powershell.exe",
            "success":true,
            "stdout":"ARCH=x86_64\nWORKDIR=C:\\Work\nHOME=C:\\Users\\Ringo\nTEMP=C:\\Temp\nHOSTNAME=TESTBOX\nTOOL=git.exe\nTOOL=node.exe\n"
        });
        let result = before_send(
            &json!({"text":"!chat2hand","jobResult":job_result}),
            &ready(),
        )
        .unwrap();
        let text = result["text"].as_str().unwrap();
        assert!(text.contains("Current host environment discovered by Chat2Hand:"));
        assert!(text.contains("- Platform: windows"));
        assert!(text.contains("- Shell: powershell.exe"));
        assert!(text.contains("- Hostname: TESTBOX"));
        assert!(text.contains("Verified command-line tools discovered by Chat2Hand:"));
        assert!(text.contains("- git.exe"));
        assert!(text.contains("- node.exe"));
        assert!(text.contains("informative, not exhaustive"));
        assert!(text.contains("You are not limited to these commands"));
    }

    #[test]
    fn chat2hand_command_transforms_provider_text_after_discovery() {
        let job_result = json!({
            "kind":"shell",
            "platform":"windows",
            "shell":"powershell.exe",
            "success":true,
            "stdout":"ARCH=x86_64\n"
        });
        let result = before_send(
            &json!({"text":"!chat2hand","jobResult":job_result}),
            &ready(),
        )
        .unwrap();
        let text = result["text"].as_str().unwrap();
        assert_ne!(text, "!chat2hand");
        assert!(text.contains("Chat2Hand module loaded!"));
    }

    #[test]
    fn exact_date_command_is_intercepted() {
        let result = before_response_commit(&json!({"text":"!job date"}), &ready()).unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "date");
    }

    #[test]
    fn date_command_mentioned_in_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"I will use !job date to check."}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn date_command_allows_outer_whitespace_only() {
        let result =
            before_response_commit(&json!({"text":"\n  !job date  \r\n"}), &ready()).unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "date");
    }

    #[test]
    fn exact_time_command_is_intercepted() {
        let result = before_response_commit(&json!({"text":"!job time"}), &ready()).unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "time");
    }

    #[test]
    fn time_command_mentioned_in_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"The command would be !job time."}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn memory_save_command_is_parsed() {
        let result = before_response_commit(
            &json!({"text":"!job memory save preferences.shell PowerShell"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "memory");
        assert_eq!(result["jobRequest"]["operation"], "save");
        assert_eq!(result["jobRequest"]["key"], "preferences.shell");
        assert_eq!(result["jobRequest"]["value"], "PowerShell");
    }

    #[test]
    fn memory_save_preserves_spaces_in_value() {
        let result = before_response_commit(
            &json!({"text":"!job memory save project.note Use exact release artifacts only"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["jobRequest"]["value"], "Use exact release artifacts only");
    }

    #[test]
    fn memory_get_command_is_parsed() {
        let result = before_response_commit(
            &json!({"text":"!job memory get preferences.shell"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["operation"], "get");
        assert_eq!(result["jobRequest"]["key"], "preferences.shell");
    }

    #[test]
    fn malformed_memory_commands_are_suppressed_for_retry() {
        let save = before_response_commit(
            &json!({"text":"!job memory save only-a-key"}),
            &ready(),
        )
        .unwrap();
        let get = before_response_commit(
            &json!({"text":"!job memory get   "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(save["suppress"], true);
        assert_eq!(get["suppress"], true);
        assert!(save["continuationText"].is_string());
        assert!(get["continuationText"].is_string());
    }

    #[test]
    fn memory_search_command_is_parsed() {
        let result = before_response_commit(
            &json!({"text":"!job memory search preferred shell"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "memory");
        assert_eq!(result["jobRequest"]["operation"], "search");
        assert_eq!(result["jobRequest"]["query"], "preferred shell");
    }

    #[test]
    fn memory_search_preserves_query_spaces() {
        let result = before_response_commit(
            &json!({"text":"!job memory search RemoteHand release process"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["jobRequest"]["query"], "RemoteHand release process");
    }

    #[test]
    fn empty_memory_search_is_suppressed_for_retry() {
        let result = before_response_commit(
            &json!({"text":"!job memory search    "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result["continuationText"].is_string());
    }

    #[test]
    fn memory_history_command_is_parsed() {
        let result = before_response_commit(
            &json!({"text":"!job memory history preferences.shell"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "memory");
        assert_eq!(result["jobRequest"]["operation"], "history");
        assert_eq!(result["jobRequest"]["key"], "preferences.shell");
    }

    #[test]
    fn empty_memory_history_is_suppressed_for_retry() {
        let result = before_response_commit(
            &json!({"text":"!job memory history    "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result["continuationText"].is_string());
    }

    #[test]
    fn shell_command_is_parsed() {
        let result = before_response_commit(
            &json!({"text":"!job shell hostname"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "shell");
        assert_eq!(result["jobRequest"]["command"], "hostname");
    }

    #[test]
    fn job_requests_include_safe_trace_label_metadata() {
        let cases = [
            ("!job date", "!job date"),
            ("!job time", "!job time"),
            ("!job shell echo do-not-display", "!job shell"),
            ("!job memory get preferences.shell", "!job memory get"),
            ("!job file read {\\"path\\":\\"test.txt\\"}", "!job file read"),
        ];

        for (command, expected_label) in cases {
            let result =
                before_response_commit(&json!({"text":command}), &ready()).unwrap();
            assert_eq!(
                result["jobRequest"]["traceLabel"],
                expected_label,
                "trace label for {command}"
            );
        }

        let shell =
            before_response_commit(&json!({"text":"!job shell echo do-not-display"}), &ready())
                .unwrap();
        assert_eq!(shell["jobRequest"]["traceLabel"], "!job shell");
        assert!(!shell["jobRequest"]["traceLabel"]
            .as_str()
            .unwrap()
            .contains("do-not-display"));
    }

    #[test]
    fn shell_command_preserves_arguments() {
        let result = before_response_commit(
            &json!({"text":"!job shell echo hello world"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["jobRequest"]["command"], "echo hello world");
    }

    #[test]
    fn empty_shell_command_is_suppressed_for_retry() {
        let result = before_response_commit(
            &json!({"text":"!job shell    "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result["continuationText"].is_string());
    }

    #[test]
    fn oversized_shell_command_is_suppressed_for_smaller_retry() {
        let command = "x".repeat(MAX_SHELL_COMMAND_CHARS + 1);
        let result = before_response_commit(
            &json!({"text":format!("!job shell {command}")}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result.get("jobRequest").is_none());
        let continuation = result["continuationText"].as_str().unwrap();
        assert!(continuation.contains("too large"));
        assert!(continuation.contains("smaller sequential shell jobs"));
        assert!(continuation.contains("56000"));
    }

    #[test]
    fn shell_command_at_limit_is_still_executable() {
        let command = "x".repeat(MAX_SHELL_COMMAND_CHARS);
        let result = before_response_commit(
            &json!({"text":format!("!job shell {command}")}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(
            result["jobRequest"]["command"].as_str().unwrap().chars().count(),
            MAX_SHELL_COMMAND_CHARS
        );
    }

    #[test]
    fn native_file_write_parses_json_without_shell_quoting() {
        let result = before_response_commit(
            &json!({
                "text":"!job file write {\"path\":\"C:\\\\temp\\\\demo.txt\",\"content\":\"alpha\\nbeta\"}"
            }),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert_eq!(result["jobRequest"]["kind"], "file");
        assert_eq!(result["jobRequest"]["operation"], "write");
        assert_eq!(result["jobRequest"]["path"], "C:\\temp\\demo.txt");
        assert_eq!(result["jobRequest"]["content"], "alpha\nbeta");
    }

    #[test]
    fn native_file_patch_requires_read_and_write_permissions() {
        let result = before_response_commit(
            &json!({
                "text":"!job file patch {\"path\":\"C:\\\\temp\\\\demo.txt\",\"old\":\"alpha\",\"new\":\"omega\"}"
            }),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["jobRequest"]["kind"], "file");
        assert_eq!(result["jobRequest"]["operation"], "patch");
        assert_eq!(result["jobRequest"]["old"], "alpha");
        assert_eq!(result["jobRequest"]["new"], "omega");
    }

    #[test]
    fn malformed_native_file_job_is_suppressed_for_retry() {
        let result = before_response_commit(
            &json!({"text":"!job file write not-json"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result.get("jobRequest").is_none());
        assert!(result["continuationText"]
            .as_str()
            .unwrap()
            .contains("native file job was malformed"));
    }

    #[test]
    fn whole_command_shell_quotes_are_rejected_before_execution() {
        let result = before_response_commit(
            &json!({"text":"!job shell \"mkdir C:\\temp\\demo\""}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result.get("jobRequest").is_none());
        assert!(result["continuationText"]
            .as_str()
            .unwrap()
            .contains("wrapped the entire shell program in quotes"));
    }

    #[test]
    fn shell_command_mentioned_in_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"I will run !job shell hostname now."}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn prose_then_single_raw_job_line_is_suppressed_for_retry() {
        let result = before_response_commit(
            &json!({"text":"I'll fix that now!\n\n!job shell Get-Content 'C:\\temp\\portfolio.html'"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result.get("jobRequest").is_none());
        let continuation = result["continuationText"].as_str().unwrap();
        assert!(continuation.contains("combined natural-language prose"));
        assert!(continuation.contains("command was not executed"));
    }

    #[test]
    fn indented_job_example_in_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"Example:\n  !job date"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn fenced_job_example_in_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"Example:\n```text\n!job date\n```"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn multiline_command_list_in_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"Available commands:\n- !job date\n- !job time\n- !job file read <json>\n- !job shell <command>"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn multiple_raw_job_lines_in_command_list_are_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"Available commands:\n!job date\n!job time"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
        assert!(result.get("jobRequest").is_none());
        assert!(result.get("continuationText").is_none());
    }

    #[test]
    fn multiline_job_output_is_suppressed_for_retry() {
        let result = before_response_commit(
            &json!({"text":"!job shell Get-Content file.txt\nWrite-Output done"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], true);
        assert!(result.get("jobRequest").is_none());
        let continuation = result["continuationText"].as_str().unwrap();
        assert!(continuation.contains("literal CR/LF newlines"));
        assert!(continuation.contains("Do not use PowerShell here-strings"));
        assert!(continuation.contains("[Environment]::NewLine"));
        assert!(continuation.contains("Retry the same intended operation now"));
    }

    #[test]
    fn burst_throttle_allows_six_jobs_without_cooldown() {
        let mut state = JobThrottleState::default();
        for expected in 1..=CONTINUOUS_JOB_BURST_LIMIT {
            assert!(!state.record_job("conversation-a"));
            assert_eq!(state.count("conversation-a"), expected);
        }
    }

    #[test]
    fn burst_throttle_delays_seventh_job_and_starts_new_burst() {
        let mut state = JobThrottleState::default();
        for _ in 0..CONTINUOUS_JOB_BURST_LIMIT {
            assert!(!state.record_job("conversation-a"));
        }
        assert!(state.record_job("conversation-a"));
        assert_eq!(state.count("conversation-a"), 1);
        assert!(!state.record_job("conversation-a"));
        assert_eq!(state.count("conversation-a"), 2);
    }

    #[test]
    fn burst_throttle_tracks_conversations_independently() {
        let mut state = JobThrottleState::default();
        for _ in 0..CONTINUOUS_JOB_BURST_LIMIT {
            assert!(!state.record_job("conversation-a"));
        }
        assert!(!state.record_job("conversation-b"));
        assert!(state.record_job("conversation-a"));
        assert_eq!(state.count("conversation-a"), 1);
        assert_eq!(state.count("conversation-b"), 1);
    }

    #[test]
    fn burst_throttle_reset_ends_continuous_chain() {
        let mut state = JobThrottleState::default();
        for _ in 0..CONTINUOUS_JOB_BURST_LIMIT {
            assert!(!state.record_job("conversation-a"));
        }
        state.reset("conversation-a");
        assert_eq!(state.count("conversation-a"), 0);
        assert!(!state.record_job("conversation-a"));
        assert_eq!(state.count("conversation-a"), 1);
    }

    #[test]
    fn provider_retry_delay_rounds_up_and_adds_safety_buffer() {
        let message = "Gemini API 429 Too Many Requests: Please retry in 40.504965726s.";
        assert_eq!(provider_retry_seconds(message), Some(40.504965726));
        assert_eq!(provider_retry_delay_secs(message), Some(60));
        assert_eq!(
            provider_retry_delay_secs("Gemini API 429: Please retry in 3.2s."),
            Some(20)
        );
        assert_eq!(
            provider_retry_delay_secs("Gemini API 429: Please retry in 60s."),
            Some(70)
        );
    }

    #[test]
    fn provider_retry_ignores_unhandled_errors() {
        assert_eq!(provider_retry_delay_secs("Gemini API 500 Internal Server Error"), None);
        assert_eq!(provider_retry_delay_secs("Gemini API 429 Too Many Requests"), None);
    }

    #[test]
    fn provider_retry_state_counts_and_resets() {
        let mut state = ProviderRetryState::default();
        assert_eq!(state.record_retry("conversation-a"), 1);
        assert_eq!(state.record_retry("conversation-a"), 2);
        assert_eq!(state.count("conversation-a"), 2);
        state.reset("conversation-a");
        assert_eq!(state.count("conversation-a"), 0);
    }

    #[test]
    fn provider_error_requests_private_deferred_callback() {
        let result = provider_error(
            &json!({
                "conversationId":"conversation-a",
                "message":"Gemini API 429 Too Many Requests: Please retry in 40.504965726s."
            }),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["handled"], true);
        assert_eq!(result["deferMs"], 60_000);
        assert_eq!(result["continuationToken"], "provider-retry:1");
    }

    #[test]
    fn deferred_provider_retry_requests_hidden_continuation() {
        let result = deferred_turn(
            &json!({"continuationToken":"provider-retry:1"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["continueProvider"], true);
        assert_eq!(result["continuationText"], PROVIDER_RETRY_NUDGE);
    }

    #[test]
    fn throttle_constants_match_default_policy() {
        assert_eq!(CONTINUOUS_JOB_BURST_LIMIT, 6);
        assert_eq!(CONTINUOUS_JOB_COOLDOWN_SECS, 10);
        assert_eq!(THROTTLE_STATE_FILE, ".chat2hand-throttle-state.json");
    }

    #[test]
    fn bootstrap_requires_shell_side_effect_verification() {
        let raw = include_str!("../bootstrap.md");
        assert!(raw.contains("verify the requested result directly"));
        assert!(raw.contains("verify the expected path exists"));
        assert!(raw.contains("Do not HTML-encode quotes"));
        assert!(raw.contains("one or two reasonable corrective attempts"));
    }

    #[test]
    fn bootstrap_prefers_native_file_jobs_for_text_files() {
        let raw = include_str!("../bootstrap.md");
        assert!(raw.contains("Prefer native `!job file ...` operations"));
        assert!(raw.contains("one physical line"));
        assert!(raw.contains("write` followed by ordered `append` jobs"));
        assert!(raw.contains("Use `file read` for source inspection"));
        assert!(raw.contains("Do not use shell to transport large source-file bodies"));
    }

    #[test]
    fn bootstrap_requires_general_operator_restraint() {
        let raw = include_str!("../bootstrap.md");
        assert!(raw.contains("least disruptive action"));
        assert!(raw.contains("Preserve existing user work"));
        assert!(raw.contains("make larger changes than the task requires"));
        assert!(raw.contains("inspect the relevant existing files/state first"));
        assert!(raw.contains("Do not recreate existing folders, redownload existing assets"));
        assert!(raw.contains("Keep changes scoped to the requested delta"));
        assert!(raw.contains("Treat explicit negative or limiting requirements literally"));
        assert!(raw.contains("do not add simulated behavior"));
        assert!(raw.contains("safer, narrower interpretation"));
        assert!(raw.contains("ask before proceeding"));
    }

    #[test]
    fn bootstrap_requires_general_tool_loop_discipline() {
        let raw = include_str!("../bootstrap.md");
        assert!(raw.contains("only the number of tool calls needed"));
        assert!(raw.contains("Do not keep investigating once"));
        assert!(raw.contains("substantially equivalent checks"));
        assert!(raw.contains("short, purposeful sequence"));
        assert!(raw.contains("continuous-job cooldown rather than by a fixed host iteration ceiling"));
        assert!(raw.contains("stop naturally once the requested outcome is established"));
    }

    #[test]
    fn bootstrap_requires_strict_tool_call_output() {
        let raw = include_str!("../bootstrap.md");
        assert!(raw.contains("entire response MUST be exactly one valid, single-line !job command"));
        assert!(raw.contains("Never combine a natural-language answer and a !job command"));
        assert!(raw.contains("A response containing both prose and !job is invalid"));
        assert!(raw.contains("Wrong example:"));
        assert!(raw.contains("Correct example:"));
    }
}
