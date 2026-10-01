use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, ErrorKind, Read, Write};

const MODULE_ID: &str = "chat2hand";
const MODULE_VERSION: &str = "0.1.0";
const MODULE_API_VERSION: u32 = 1;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_TEXT_CHARS: usize = 400_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModuleHello<'a> {
    #[serde(rename = "type")]
    message_type: &'static str,
    module_id: &'a str,
    api_version: u32,
    module_version: &'a str,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostEnvironment {
    #[serde(default)]
    platform: String,
    #[serde(default)]
    os: String,
    #[serde(default)]
    architecture: String,
    #[serde(default)]
    shell: String,
    #[serde(default)]
    working_directory: String,
    #[serde(default)]
    home_directory: String,
    #[serde(default)]
    temp_directory: String,
    #[serde(default)]
    path_separator: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    detected_cli_tools: Vec<String>,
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
    #[serde(default)]
    environment: HostEnvironment,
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

fn environment_bootstrap(environment: &HostEnvironment) -> String {
    let show = |value: &str| {
        if value.trim().is_empty() {
            "unknown".to_string()
        } else {
            value.trim().to_string()
        }
    };
    let tools = if environment.detected_cli_tools.is_empty() {
        "- No common PATH-resolvable CLI tools were pre-detected.".to_string()
    } else {
        environment
            .detected_cli_tools
            .iter()
            .take(64)
            .map(|tool| format!("- {tool}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    format!(
        "Current host environment:\n- Platform: {}\n- OS: {}\n- Architecture: {}\n- Shell: {}\n- Working directory: {}\n- Home directory: {}\n- Temp directory: {}\n- Path separator: {}\n- Hostname: {}\n\nAvailable command-line tools detected from the current environment:\n{}\n\nThis detected tool list is informative, not exhaustive. You are not limited to these commands. When a task calls for another command, discover and use other tools available in the current shell environment as needed. If availability is uncertain, check first rather than assuming.",
        show(&environment.platform),
        show(&environment.os),
        show(&environment.architecture),
        show(&environment.shell),
        show(&environment.working_directory),
        show(&environment.home_directory),
        show(&environment.temp_directory),
        show(&environment.path_separator),
        show(&environment.hostname),
        tools,
    )
}

fn load_bootstrap(ready: &HostReady) -> Result<String, String> {
    let raw = fs::read_to_string("bootstrap.md")
        .map_err(|error| format!("cannot read Chat2Hand bootstrap: {error}"))?;
    let text = raw.trim();
    if text.is_empty() {
        return Err("Chat2Hand bootstrap is empty or too large".to_string());
    }
    let combined = format!("{text}\n\n{}", environment_bootstrap(&ready.environment));
    if combined.chars().count() > MAX_TEXT_CHARS {
        return Err("Chat2Hand bootstrap is empty or too large".to_string());
    }
    Ok(combined)
}

fn before_send(params: &Value, ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "messages.inspect") {
        return Err("Chat2Hand requires messages.inspect".to_string());
    }
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("");

    if text == "!chat2hand" {
        if !has_permission(ready, "messages.transform") {
            return Err("Chat2Hand requires messages.transform".to_string());
        }
        return Ok(json!({"text":load_bootstrap(ready)?}));
    }

    Ok(json!({"text":text}))
}

fn before_response_commit(params: &Value, ready: &HostReady) -> Result<Value, String> {
    if !has_permission(ready, "responses.intercept") {
        return Err("Chat2Hand requires responses.intercept".to_string());
    }

    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();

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
        return Ok(json!({
            "suppress":true,
            "jobRequest":job_request
        }));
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
            return Ok(json!({"suppress":false}));
        }
        return Ok(json!({
            "suppress":true,
            "jobRequest":{"kind":"memory","operation":"save","key":key,"value":value}
        }));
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
            return Ok(json!({"suppress":false}));
        }
        return Ok(json!({
            "suppress":true,
            "jobRequest":{"kind":"memory","operation":"get","key":key}
        }));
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
            return Ok(json!({"suppress":false}));
        }
        return Ok(json!({
            "suppress":true,
            "jobRequest":{"kind":"memory","operation":"search","query":query}
        }));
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
            return Ok(json!({"suppress":false}));
        }
        return Ok(json!({
            "suppress":true,
            "jobRequest":{"kind":"memory","operation":"history","key":key}
        }));
    }

    if let Some(command) = text.strip_prefix("!job shell ") {
        if !has_permission(ready, "provider.continue")
            || !has_permission(ready, "jobs.execute")
        {
            return Err("Chat2Hand shell permissions are unavailable".to_string());
        }
        let command = command.trim();
        if command.is_empty() {
            return Ok(json!({"suppress":false}));
        }
        return Ok(json!({
            "suppress":true,
            "jobRequest":{"kind":"shell","command":command}
        }));
    }

    Ok(json!({"suppress":false}))
}


fn dispatch(request: &HostRequest, ready: &HostReady) -> Result<Value, String> {
    match request.method.as_str() {
        "messages.before_send" => before_send(&request.params, ready),
        "responses.before_commit" => before_response_commit(&request.params, ready),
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
                "jobs.execute".to_string(),
                "memory.read".to_string(),
                "memory.write".to_string(),
            ],
            environment: HostEnvironment {
                platform: "windows".to_string(),
                os: "Windows".to_string(),
                architecture: "x86_64".to_string(),
                shell: "powershell.exe".to_string(),
                working_directory: r"C:\Users\Ringo".to_string(),
                home_directory: r"C:\Users\Ringo".to_string(),
                temp_directory: r"C:\Temp".to_string(),
                path_separator: "\\".to_string(),
                hostname: "TESTBOX".to_string(),
                detected_cli_tools: vec![
                    "git.exe".to_string(),
                    "npm.cmd".to_string(),
                    "powershell.exe".to_string(),
                ],
            },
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
    fn chat2hand_bootstrap_includes_host_environment() {
        let result = before_send(&json!({"text":"!chat2hand"}), &ready()).unwrap();
        let text = result["text"].as_str().unwrap();
        assert!(text.contains("Current host environment:"));
        assert!(text.contains("- Platform: windows"));
        assert!(text.contains("- Shell: powershell.exe"));
        assert!(text.contains("- git.exe"));
        assert!(text.contains("- npm.cmd"));
        assert!(text.contains("informative, not exhaustive"));
        assert!(text.contains("You are not limited to these commands"));
        assert!(text.contains("check first rather than assuming"));
    }

    #[test]
    fn chat2hand_command_transforms_provider_text() {
        let result = before_send(&json!({"text":"!chat2hand"}), &ready()).unwrap();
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
    fn date_command_with_surrounding_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"I will use !job date to check."}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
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
    fn time_command_with_surrounding_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"The command would be !job time."}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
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
    fn malformed_memory_commands_are_not_intercepted() {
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
        assert_eq!(save["suppress"], false);
        assert_eq!(get["suppress"], false);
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
    fn empty_memory_search_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"!job memory search    "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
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
    fn empty_memory_history_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"!job memory history    "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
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
    fn shell_command_preserves_arguments() {
        let result = before_response_commit(
            &json!({"text":"!job shell echo hello world"}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["jobRequest"]["command"], "echo hello world");
    }

    #[test]
    fn empty_shell_command_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"!job shell    "}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
    }

    #[test]
    fn shell_command_with_surrounding_prose_is_not_intercepted() {
        let result = before_response_commit(
            &json!({"text":"I will run !job shell hostname now."}),
            &ready(),
        )
        .unwrap();
        assert_eq!(result["suppress"], false);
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
    fn bootstrap_requires_general_operator_restraint() {
        let raw = include_str!("../bootstrap.md");
        assert!(raw.contains("least disruptive action"));
        assert!(raw.contains("Preserve existing user work"));
        assert!(raw.contains("make larger changes than the task requires"));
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
        assert!(raw.contains("emergency safety ceiling, not a target"));
    }
}
