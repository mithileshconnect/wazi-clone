use super::*;

#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
struct ProviderRuntime {
    endpoint: String,
    model: String,
    key: SecretValue,
}

#[cfg(not(target_arch = "wasm32"))]
fn checked_completion(
    endpoint: &str,
    model: &str,
    api_key: &str,
    prompt: &str,
    original: &str,
) -> Result<String, String> {
    let response = call_completion(endpoint, model, api_key, prompt, 4096)?;
    let protected = adaptive::protect_result(original, &response);
    if protected == original {
        return Err("The provider rewrite did not pass prompt-preservation checks or made no meaningful change.".to_owned());
    }
    Ok(protected)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_strategy(
    config: &RefineConfig,
    prompt: String,
    primary_key: SecretValue,
    secondary_key: Option<SecretValue>,
    original: &str,
) -> Result<String, String> {
    let primary = ProviderRuntime {
        endpoint: config.primary_endpoint.clone(),
        model: config.primary_model.clone(),
        key: primary_key,
    };
    match config.strategy {
        Strategy::Primary => checked_completion(
            &primary.endpoint, &primary.model, primary.key.as_str(), &prompt, original,
        ),
        Strategy::Fallback => {
            let secondary_key = secondary_key.ok_or_else(|| "The secondary API key is missing.".to_owned())?;
            match checked_completion(
                &primary.endpoint, &primary.model, primary.key.as_str(), &prompt, original,
            ) {
                Ok(result) => Ok(result),
                Err(primary_error) => {
                    let endpoint = config.secondary_endpoint.clone();
                    let model = config.secondary_model.clone();
                    checked_completion(&endpoint, &model, secondary_key.as_str(), &prompt, original)
                        .map_err(|secondary_error| format!(
                            "Primary failed: {primary_error}. Fallback failed: {secondary_error}"
                        ))
                }
            }
        }
        Strategy::Race => {
            let secondary_key = secondary_key.ok_or_else(|| "The secondary API key is missing.".to_owned())?;
            let (sender, receiver) = mpsc::channel::<Result<String, String>>();
            let primary_sender = sender.clone();
            let primary_prompt = prompt.clone();
            let primary_original = original.to_owned();
            let primary_endpoint = primary.endpoint.clone();
            let primary_model = primary.model.clone();
            let primary_secret = primary.key;
            let _primary_worker = std::thread::Builder::new()
                .name("wazi-refine-primary".to_owned())
                .spawn(move || {
                    let result = checked_completion(
                        &primary_endpoint, &primary_model, primary_secret.as_str(),
                        &primary_prompt, &primary_original,
                    );
                    let _ = primary_sender.send(result);
                })
                .map_err(|err| format!("Could not start primary request: {err}"))?;
            let secondary_sender = sender.clone();
            let secondary_prompt = prompt;
            let secondary_original = original.to_owned();
            let secondary_endpoint = config.secondary_endpoint.clone();
            let secondary_model = config.secondary_model.clone();
            let _secondary_worker = std::thread::Builder::new()
                .name("wazi-refine-secondary".to_owned())
                .spawn(move || {
                    let result = checked_completion(
                        &secondary_endpoint, &secondary_model, secondary_key.as_str(),
                        &secondary_prompt, &secondary_original,
                    );
                    let _ = secondary_sender.send(result);
                })
                .map_err(|err| format!("Could not start secondary request: {err}"))?;
            drop(sender);
            let mut errors = Vec::new();
            for _ in 0..2 {
                match receiver.recv() {
                    Ok(Ok(result)) => return Ok(result),
                    Ok(Err(err)) => errors.push(err),
                    Err(_) => break,
                }
            }
            Err(errors.join(" | ").if_empty("Both providers failed to return a response."))
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn call_completion(endpoint: &str, model: &str, api_key: &str, prompt: &str, max_tokens: u64) -> Result<String, String> {
    let agent = net_trust::build_agent(
        net_trust::agent_config()
            .timeout_global(Some(Duration::from_secs(45)))
            .http_status_as_error(false)
            .max_redirects(2)
            .build(),
    );
    let request_url = chat_completions_url(endpoint)?;
    let body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "You are a lossless prompt editor. Return only the improved prompt. NEVER delete, omit, weaken, or summarize away any user-provided instruction or meaningful detail. Preserve every observation, criticism, comparison between versions, reason, example, reference, alternative, constraint, question, requested deliverable, and desired change. Keep what the user says is already better AND what still needs fixing. You may reorganize and clarify, but every distinct point must remain explicit; when in doubt, preserve the original wording. Do not replace a detailed request with a generic task summary. Do not invent missing facts."},
            {"role": "user", "content": prompt}
        ],
        "temperature": 0.2,
        "max_tokens": max_tokens
    });
    let mut response = agent
        .post(&request_url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .send(body.to_string())
        .map_err(|err| format!("Provider request failed: {}", err))?;
    let status = response.status().as_u16();
    let bytes = response.body_mut().with_config().limit(MAX_RESPONSE_BYTES).read_to_vec()
        .map_err(|err| format!("Could not read provider response: {err}"))?;
    if status < 200 || status >= 300 {
        let message = serde_json::from_slice::<Value>(&bytes).ok()
            .and_then(|value| value["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let detail = if message.is_empty() { String::new() } else { format!(": {}", message.chars().take(240).collect::<String>()) };
        return Err(format!("Provider returned HTTP {status}{detail}"));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Provider returned invalid JSON.".to_owned())?;
    let choice = value["choices"].as_array()
        .and_then(|choices| choices.first())
        .ok_or_else(|| "Provider response did not include a completion choice.".to_owned())?;
    if matches!(choice["finish_reason"].as_str(), Some("length" | "max_tokens")) {
        return Err("Provider response reached its output-token limit; the original prompt was kept.".to_owned());
    }
    let content = &choice["message"]["content"];
    let output = if let Some(text) = content.as_str() {
        text.to_owned()
    } else if let Some(parts) = content.as_array() {
        parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n")
    } else {
        String::new()
    };
    let output = output.trim().to_owned();
    if output.is_empty() {
        return Err("Provider returned an empty response.".to_owned());
    }
    if output.len() > MAX_PROMPT_BYTES {
        return Err("Provider response exceeded the 64 KiB prompt limit.".to_owned());
    }
    Ok(output)
}

trait IfEmpty {
    fn if_empty(self, fallback: &str) -> String;
}
impl IfEmpty for String {
    fn if_empty(self, fallback: &str) -> String {
        if self.is_empty() { fallback.to_owned() } else { self }
    }
}

