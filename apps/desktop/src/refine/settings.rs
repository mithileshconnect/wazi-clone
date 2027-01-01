use super::*;

use opencode_ui::{scroller::scroller, widgets::DialogKind};
use rune::{col, row, spacer};
use rune_kit::{ButtonVariant, Select, SelectAppearance, TextInput};
use super::context::RefineContextSnapshot;
#[cfg(not(target_arch = "wasm32"))]
use super::provider::call_completion;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

fn input_changed(s: &mut App, tx: &mut Tx) {
    s.kernel.slots.get_mut(&REFINE).message = None;
    tx.instant();
}

fn primary_endpoint_edit(s: &mut App) -> Option<&mut TextEdit> { Some(&mut s.kernel.slots.get_mut(&REFINE).primary_endpoint) }
fn primary_model_edit(s: &mut App) -> Option<&mut TextEdit> { Some(&mut s.kernel.slots.get_mut(&REFINE).primary_model) }
fn primary_key_edit(s: &mut App) -> Option<&mut TextEdit> { Some(&mut s.kernel.slots.get_mut(&REFINE).primary_key) }
fn secondary_endpoint_edit(s: &mut App) -> Option<&mut TextEdit> { Some(&mut s.kernel.slots.get_mut(&REFINE).secondary_endpoint) }
fn secondary_model_edit(s: &mut App) -> Option<&mut TextEdit> { Some(&mut s.kernel.slots.get_mut(&REFINE).secondary_model) }
fn secondary_key_edit(s: &mut App) -> Option<&mut TextEdit> { Some(&mut s.kernel.slots.get_mut(&REFINE).secondary_key) }

fn field(p: &Pal, key: &'static str, label: &'static str, edit: &TextEdit, get_edit: fn(&mut App) -> Option<&mut TextEdit>, placeholder: &'static str, secure: bool, busy: bool) -> El {
    let k = kit(p);
    let mut input = TextInput::new(edit)
        .placeholder(placeholder)
        .label(label)
        .spellcheck(false)
        .width(None)
        .height(28.0)
        .plain()
        .text_style(INPUT_STYLE)
        .disabled(busy)
        .on_edit_opt(get_edit)
        .on_change(input_changed);
    if secure {
        input = input.secure();
    }
    input.build(&k).key(key).w_full().shrink().min_w(0.0)
}


fn test_and_save(s: &mut App, _tx: &mut Tx) {
    ensure_loaded(s);
    let (config, primary_endpoint, secondary_endpoint, primary_input, secondary_input) = {
        let state = s.kernel.slots.get_mut(&REFINE);
        if state.busy {
            return;
        }

        let mut config = config_from_ui(state);
        let primary_key_present = state.primary_has_key || !state.primary_key.text.trim().is_empty();
        let secondary_key_present = state.secondary_has_key || !state.secondary_key.text.trim().is_empty();
        config.primary_has_key = primary_key_present;
        config.secondary_has_key = secondary_key_present;

        if let Err(err) = validate_config(&config, primary_key_present, secondary_key_present) {
            state.message = Some((err, true));
            return;
        }
        if state.primary_key.text.len() > secrets::MAX_SECRET_BYTES
            || state.secondary_key.text.len() > secrets::MAX_SECRET_BYTES
        {
            state.message = Some((format!("API keys must be no larger than {} bytes.", secrets::MAX_SECRET_BYTES), true));
            return;
        }

        let primary_endpoint = match validate_endpoint(&config.primary_endpoint) {
            Ok(endpoint) => endpoint,
            Err(err) => {
                state.message = Some((err, true));
                return;
            }
        };
        let secondary_endpoint = if config.secondary_endpoint.trim().is_empty() {
            String::new()
        } else {
            match validate_endpoint(&config.secondary_endpoint) {
                Ok(endpoint) => endpoint,
                Err(err) => {
                    state.message = Some((err, true));
                    return;
                }
            }
        };

        // Take secret input only after all local validation succeeds. The TextEdits are always
        // blanked before the worker is launched so key material is not retained by the settings UI.
        let primary_input = SecretValue::new(std::mem::take(&mut state.primary_key.text));
        let secondary_input = SecretValue::new(std::mem::take(&mut state.secondary_key.text));
        state.busy = true;
        state.message = None;
        (config, primary_endpoint, secondary_endpoint, primary_input, secondary_input)
    };

    let store = secrets::default_store();
    s.job(move |_server| {
        #[cfg(target_arch = "wasm32")]
        let (primary_saved, secondary_saved, result): (bool, bool, Result<(), String>) = (
            false,
            false,
            Err("The operating system credential store is available only in the native desktop build.".to_owned()),
        );
        #[cfg(not(target_arch = "wasm32"))]
        let (primary_saved, secondary_saved, result) = {
            // Save credentials before testing connectivity. A provider can accept the key but
            // return an empty/non-standard test response; that must not discard the user's key.
            let mut primary_saved = false;
            let mut secondary_saved = false;
            let result = (|| {
                let primary_key = if primary_input.as_str().is_empty() {
                    let key = secrets::get_in(&store, KEYRING_NAMESPACE, PRIMARY_KEY)
                        .ok_or_else(|| "The saved primary API key could not be read. Enter it again.".to_owned())?;
                    primary_saved = true;
                    key
                } else {
                    if !secrets::set_in(&store, KEYRING_NAMESPACE, PRIMARY_KEY, primary_input.as_str()) {
                        return Err("The primary API key could not be saved to the OS credential store.".to_owned());
                    }
                    primary_saved = true;
                    primary_input.clone()
                };

                let secondary_key = if secondary_input.as_str().is_empty() {
                    secrets::get_in(&store, KEYRING_NAMESPACE, SECONDARY_KEY).map(|key| {
                        secondary_saved = true;
                        key
                    })
                } else {
                    if !secrets::set_in(&store, KEYRING_NAMESPACE, SECONDARY_KEY, secondary_input.as_str()) {
                        return Err("The secondary API key could not be saved to the OS credential store.".to_owned());
                    }
                    secondary_saved = true;
                    Some(secondary_input.clone())
                };

                // Use enough output tokens for providers with reasoning/preamble overhead.
                let _ = call_completion(&primary_endpoint, &config.primary_model, primary_key.as_str(), "Reply with exactly: OK.", 512)?;
                if !secondary_endpoint.is_empty() && config.strategy != Strategy::Primary {
                    let key = secondary_key.as_ref()
                        .ok_or_else(|| "The saved secondary API key could not be read. Enter it again.".to_owned())?;
                    let _ = call_completion(&secondary_endpoint, &config.secondary_model, key.as_str(), "Reply with exactly: OK.", 512)?;
                }
                Ok(())
            })();
            (primary_saved, secondary_saved, result)
        };

        Box::new(move |s: &mut App, tx: &mut Tx| {
            let state = s.kernel.slots.get_mut(&REFINE);
            state.busy = false;
            state.primary_key = TextEdit::new("");
            state.secondary_key = TextEdit::new("");
            state.primary_has_key = primary_saved;
            state.secondary_has_key = secondary_saved;
            if primary_saved {
                let mut saved = config.clone();
                saved.primary_has_key = true;
                saved.secondary_has_key = secondary_saved;
                persist_config(&saved);
            }
            match result {
                Ok(()) => {
                    let mut saved = config.clone();
                    saved.primary_has_key = true;
                    saved.secondary_has_key = secondary_saved;
                    state.primary_has_key = true;
                    state.secondary_has_key = secondary_saved;
                    persist_config(&saved);
                    state.message = Some(("Connection tested and settings saved.".to_owned(), false));

                }
                Err(err) => {
                    let message = if primary_saved {
                        format!("API key saved, but the connection test failed: {err}")
                    } else {
                        err.clone()
                    };
                    state.message = Some((message.clone(), true));
                    crate::status_toast::fail(s, "Refine settings", &message);
                }
            }
            tx.animated();
        }) as crate::jobs::Apply
    });
}

fn fetch_models(s: &mut App, primary: bool, _tx: &mut Tx) {
    ensure_loaded(s);
    let state = s.kernel.slots.get_mut(&REFINE);
    if state.busy {
        return;
    }
    let endpoint = if primary { state.primary_endpoint.text.trim() } else { state.secondary_endpoint.text.trim() }.to_owned();
    if endpoint.is_empty() {
        state.message = Some(("Enter the provider API endpoint before fetching models.".to_owned(), true));
        return;
    }
    let store = secrets::default_store();
    let key_id = if primary { PRIMARY_KEY } else { SECONDARY_KEY };
    let typed_key = if primary { state.primary_key.text.trim() } else { state.secondary_key.text.trim() }.to_owned();
    state.busy = true;
    state.message = None;
    s.job(move |_server| {
        #[cfg(target_arch = "wasm32")]
        let result: Result<Vec<String>, String> = Err("Model discovery requires the native desktop build.".to_owned());
        #[cfg(not(target_arch = "wasm32"))]
        let result = (|| {
            let key = if typed_key.is_empty() {
                secrets::get_in(&store, KEYRING_NAMESPACE, key_id)
                    .ok_or_else(|| "No saved API key was found. Save the provider key first.".to_owned())?
            } else {
                SecretValue::new(typed_key)
            };
            fetch_provider_models(&endpoint, key.as_str())
        })();
        Box::new(move |s: &mut App, tx: &mut Tx| {
            let state = s.kernel.slots.get_mut(&REFINE);
            state.busy = false;
            match result {
                Ok(models) if models.is_empty() => {
                    state.message = Some(("The provider returned no model IDs. Enter a model ID manually.".to_owned(), true));
                    crate::status_toast::fail(s, "Refine models", "The provider returned no available models.");
                }
                Ok(models) => {
                    if primary {
                        state.primary_models = models;
                        state.primary_models_open = true;
                    } else {
                        state.secondary_models = models;
                        state.secondary_models_open = true;
                    }
                    state.message = Some((format!("Fetched {} models. Choose one from the dropdown.", if primary { state.primary_models.len() } else { state.secondary_models.len() }), false));

                }
                Err(err) => {
                    state.message = Some((err.clone(), true));
                    crate::status_toast::fail(s, "Refine models", &err);
                }
            }
            tx.animated();
        }) as crate::jobs::Apply
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_provider_models(endpoint: &str, api_key: &str) -> Result<Vec<String>, String> {
    let models_url = provider_models_url(endpoint)?;
    let agent = net_trust::build_agent(
        net_trust::agent_config()
            .timeout_global(Some(Duration::from_secs(25)))
            .http_status_as_error(false)
            .max_redirects(2)
            .build(),
    );
    let mut response = agent.get(&models_url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Accept", "application/json")
        .call()
        .map_err(|err| format!("Could not fetch provider models: {err}"))?;
    let status = response.status().as_u16();
    let bytes = response.body_mut().with_config().limit(1024 * 1024).read_to_vec()
        .map_err(|err| format!("Could not read provider model list: {err}"))?;
    if status < 200 || status >= 300 {
        let message = serde_json::from_slice::<Value>(&bytes).ok()
            .and_then(|value| value["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let detail = if message.is_empty() { String::new() } else { format!(": {}", message.chars().take(220).collect::<String>()) };
        return Err(format!("Provider model list returned HTTP {status}{detail}"));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Provider returned an invalid model list.".to_owned())?;
    let mut models = value["data"].as_array().into_iter().flatten()
        .filter_map(|item| item["id"].as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    models.sort();
    models.dedup();
    Ok(models)
}

fn model_select(s: &App, p: &Pal, primary: bool, layer: &mut Vec<El>) -> El {
    let state = s.kernel.slots.get(&REFINE);
    let (models, current, open) = if primary {
        (&state.primary_models, state.primary_model.text.as_str(), state.primary_models_open)
    } else {
        (&state.secondary_models, state.secondary_model.text.as_str(), state.secondary_models_open)
    };
    let k = kit(p);
    Select::new(if primary { "refine-primary-model-select" } else { "refine-secondary-model-select" }, models)
        .label("Model")
        .placeholder("Fetch models to choose")
        .appearance(SelectAppearance::Field)
        .fill()
        .current((!current.trim().is_empty()).then_some(current))
        .open(open)
        .on_toggle(move |s: &mut App| {
            let state = s.kernel.slots.get_mut(&REFINE);
            if primary { state.primary_models_open = !state.primary_models_open; }
            else { state.secondary_models_open = !state.secondary_models_open; }
        })
        .on_close(move |s: &mut App| {
            let state = s.kernel.slots.get_mut(&REFINE);
            if primary { state.primary_models_open = false; }
            else { state.secondary_models_open = false; }
        })
        .on_choose(move |s: &mut App, value: &str, tx: &mut Tx| {
            let state = s.kernel.slots.get_mut(&REFINE);
            if primary {
                state.primary_model = TextEdit::new(value);
                state.primary_models_open = false;
            } else {
                state.secondary_model = TextEdit::new(value);
                state.secondary_models_open = false;
            }
            state.message = None;
            tx.instant();
        })
        .build(&k, layer)
}

fn forget_keys(s: &mut App, _tx: &mut Tx) {
    ensure_loaded(s);
    let (primary_expected, secondary_expected) = {
        let state = s.kernel.slots.get(&REFINE);
        if state.busy {
            return;
        }
        (state.primary_has_key, state.secondary_has_key)
    };
    s.kernel.slots.get_mut(&REFINE).busy = true;
    let store = secrets::default_store();
    s.job(move |_server| {
        #[cfg(target_arch = "wasm32")]
        let (primary_has_key, secondary_has_key, removed) =
            (primary_expected, secondary_expected, false);
        #[cfg(not(target_arch = "wasm32"))]
        let (primary_has_key, secondary_has_key, removed) = if secrets::available_in(&store) {
            // A false delete result means either absent or backend failure. Read first so an
            // already-absent key is not treated as a failed deletion; retain the UI's known
            // presence state as a fail-closed fallback if the first read is unavailable.
            let primary_before = primary_expected
                || secrets::get_in(&store, KEYRING_NAMESPACE, PRIMARY_KEY).is_some();
            let secondary_before = secondary_expected
                || secrets::get_in(&store, KEYRING_NAMESPACE, SECONDARY_KEY).is_some();
            let primary_delete_ok = !primary_before
                || secrets::delete_in(&store, KEYRING_NAMESPACE, PRIMARY_KEY);
            let secondary_delete_ok = !secondary_before
                || secrets::delete_in(&store, KEYRING_NAMESPACE, SECONDARY_KEY);
            let primary_remaining = secrets::get_in(&store, KEYRING_NAMESPACE, PRIMARY_KEY).is_some();
            let secondary_remaining = secrets::get_in(&store, KEYRING_NAMESPACE, SECONDARY_KEY).is_some();
            let removed = primary_delete_ok
                && secondary_delete_ok
                && !primary_remaining
                && !secondary_remaining;
            (
                primary_remaining || (primary_before && !primary_delete_ok),
                secondary_remaining || (secondary_before && !secondary_delete_ok),
                removed,
            )
        } else {
            (primary_expected, secondary_expected, false)
        };
        Box::new(move |s: &mut App, tx: &mut Tx| {
            let state = s.kernel.slots.get_mut(&REFINE);
            state.busy = false;
            state.primary_has_key = primary_has_key;
            state.secondary_has_key = secondary_has_key;
            let config = config_from_ui(state);
            persist_config(&config);
            if removed {
                state.message = Some((
                    "Saved API keys cleared from the OS credential store.".to_owned(),
                    false,
                ));
            } else {
                let message = "Could not confirm that every saved API key was cleared. The remaining-key state was retained; try again.";
                state.message = Some((message.to_owned(), true));
                crate::status_toast::fail(s, "Refine settings", message);
            }
            tx.animated();
        }) as crate::jobs::Apply
    });
}

pub(crate) fn settings_card(s: &App, p: &Pal, layer: &mut Vec<El>) -> El {
    let k = kit(p);
    let state = s.kernel.slots.get(&REFINE);
    let busy = state.busy;

    // Keep the action row outside the scrolling content so errors and long context previews
    // cannot push Test & Save / Forget / Done beyond the bottom of the dialog.
    let mut body = col().w_full().gap(10.0)
        .child(text("Refine prompts with an OpenAI-compatible Chat Completions API. Enter a provider base URL (for example, https://api.groq.com/openai/v1) or a full /chat/completions URL; Wazi builds the request routes automatically.").font(widgets::BODY).color(p.muted).wrap())
        .child(text("Tip: Groq is the preferred option for GPT-OSS 120B (model ID: openai/gpt-oss-120b). NVIDIA NIM also lists this model, but its free prototype endpoint is deprecated; use a current partner or self-hosted endpoint instead.").font(widgets::BODY).color(p.accent).wrap())
        .child(text("Primary provider").font(widgets::BODY_MED).color(p.text))
        .child(field(p, "refine-primary-endpoint", "API endpoint", &state.primary_endpoint, primary_endpoint_edit, "https://api.groq.com/openai/v1", false, busy))
        .child(if state.primary_models.is_empty() {
            field(p, "refine-primary-model", "Model ID (manual fallback)", &state.primary_model, primary_model_edit, "provider/model-name", false, busy)
        } else {
            model_select(s, p, true, layer)
        })
        .child(widgets::button("Fetch models", ButtonVariant::Ghost)
            .disabled(busy)
            .on_press(|s: &mut App, tx: &mut Tx| fetch_models(s, true, tx))
            .build(&k).key("refine-primary-fetch-models"))
        .child(field(p, "refine-primary-key", "API key", &state.primary_key, primary_key_edit, if state.primary_has_key { "Saved key — leave blank to keep it" } else { "Paste API key" }, true, busy))
        .child(text("Add `for refining:` and your custom instruction at the end of your prompt to refine it according to your preferences. This instruction guides refinement only and is removed from the final prompt.").font(widgets::BODY).color(p.muted).wrap())
        .child(text("Optional secondary provider").font(widgets::BODY_MED).color(p.text))
        .child(field(p, "refine-secondary-endpoint", "Fallback / race endpoint", &state.secondary_endpoint, secondary_endpoint_edit, "https://provider.example.com/v1", false, busy))
        .child(if state.secondary_models.is_empty() {
            field(p, "refine-secondary-model", "Model ID (manual fallback)", &state.secondary_model, secondary_model_edit, "provider/model-name", false, busy)
        } else {
            model_select(s, p, false, layer)
        })
        .child(widgets::button("Fetch models", ButtonVariant::Ghost)
            .disabled(busy)
            .on_press(|s: &mut App, tx: &mut Tx| fetch_models(s, false, tx))
            .build(&k).key("refine-secondary-fetch-models"))
        .child(field(p, "refine-secondary-key", "API key", &state.secondary_key, secondary_key_edit, if state.secondary_has_key { "Saved key — leave blank to keep it" } else { "Paste API key" }, true, busy))
        .child(row().w_full().center_y().gap(8.0)
            .child(widgets::button(format!("Strategy: {}", state.strategy.label()), ButtonVariant::Ghost)
                .disabled(busy)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    let state = s.kernel.slots.get_mut(&REFINE);
                    state.strategy = state.strategy.next();
                    state.message = None;
                    tx.instant();
                }).build(&k).key("refine-strategy"))
            .child(widgets::button(if state.include_context { "Project context: On" } else { "Project context: Off" }, ButtonVariant::Ghost)
                .disabled(busy)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    let enabled = !s.kernel.slots.get(&REFINE).include_context;
                    let preview = if enabled {
                        RefineContextSnapshot::capture(s).build()
                    } else {
                        String::new()
                    };
                    let state = s.kernel.slots.get_mut(&REFINE);
                    state.include_context = enabled;
                    state.context_preview = preview;
                    state.message = None;
                    tx.instant();
                }).build(&k).key("refine-context")))
        .child(text("Context preview").font(widgets::BODY_MED).color(p.text))
        .child(text(if state.include_context {
            if state.context_preview.is_empty() {
                "No additional context is available for this composer.".to_owned()
            } else {
                state.context_preview.clone()
            }
        } else {
            "Context is disabled.".to_owned()
        }).font(widgets::BODY).color(p.muted).wrap())
        .child(text("API keys are saved in the operating system credential store, not in settings. No source files or .env files are read. Race mode sends both requests; both providers may consume quota.").font(widgets::BODY).color(p.muted).wrap());

    if let Some((message, error)) = &state.message {
        body = body.child(text(message.clone()).font(widgets::BODY).color(if *error { p.danger } else { p.accent }).wrap());
    }
    if busy {
        body = body.child(widgets::status_row(p, "refine-settings-busy", "Testing provider connection…"));
    }

    let scroll = scroller("wazi-refine-settings-scroll")
        .build::<App>(p, col().w_full().h(390.0), body);
    let footer = row().w_full().center_y().gap(8.0)
        .child(widgets::button("Test & save", ButtonVariant::Contrast)
            .disabled(busy)
            .on_press(|s: &mut App, tx: &mut Tx| test_and_save(s, tx))
            .build(&k).key("refine-save"))
        .child(widgets::button("Forget saved keys", ButtonVariant::Ghost)
            .disabled(busy || (!state.primary_has_key && !state.secondary_has_key))
            .on_press(|s: &mut App, tx: &mut Tx| forget_keys(s, tx))
            .build(&k).key("refine-forget"))
        .child(spacer())
        .child(widgets::button("Done", ButtonVariant::Ghost)
            .on_press(|s: &mut App, tx: &mut Tx| close(s, tx))
            .build(&k).key("refine-close"));

    widgets::dialog_card(p, DialogKind::Form)
        .key("wazi-refine-settings")
        .label_static("Refine settings")
        .w_full()
        .h(500.0)
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(10.0)
        .child(scroll)
        .child(footer)
}
