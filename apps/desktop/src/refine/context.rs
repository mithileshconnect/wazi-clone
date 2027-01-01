use super::*;

pub(super) fn project_context(directory: &str, session_title: &str, model: &str, agent: &str, guidance: &str) -> String {
    let mut parts = Vec::new();
    if let Some(name) = std::path::Path::new(directory).file_name().and_then(|v| v.to_str()).filter(|v| !v.is_empty()) {
        parts.push(format!("Project folder: {name}"));
    }
    if !session_title.trim().is_empty() {
        parts.push(format!("Current task/session title: {}", session_title.trim()));
    }
    if !model.trim().is_empty() && model != "/" {
        parts.push(format!("Selected model: {model}"));
    }
    if !agent.trim().is_empty() {
        parts.push(format!("Selected agent: {agent}"));
    }
    if !guidance.trim().is_empty() && guidance != "Task guides" {
        parts.push(format!("Active Wazi guidance: {guidance}"));
    }
    if let Some(architecture) = adaptive::detect_project_architecture(directory) {
        parts.push(format!("Project architecture inferred from directory metadata: {architecture}"));
    }
    let technologies = detect_project_types(directory);
    if !technologies.is_empty() {
        parts.push(format!("Project technologies inferred from allowlisted manifest dependency names: {}", technologies.join(", ")));
    }
    let mut output = parts.join("\n");
    if output.len() > MAX_CONTEXT_BYTES {
        let mut end = MAX_CONTEXT_BYTES;
        while !output.is_char_boundary(end) {
            end -= 1;
        }
        output.truncate(end);
    }
    output
}

/// Checks only a fixed allowlist of manifest filenames. It never reads file contents, .env files,
/// source files, credentials, or the repository transcript.
const MAX_CONTEXT_MANIFEST_BYTES: u64 = 256 * 1024;

/// Reads only a small, regular allowlisted manifest. Reject symlinks and oversized files so
/// context preview/request assembly cannot follow a manifest link into unrelated local files.
fn read_context_manifest(root: &std::path::Path, name: &str) -> Option<String> {
    let path = root.join(name);
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_CONTEXT_MANIFEST_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn detect_project_types(directory: &str) -> Vec<&'static str> {
    let root = std::path::Path::new(directory);
    if !root.is_dir() {
        return Vec::new();
    }

    let checks = [
        ("Cargo.toml", "Rust"),
        ("package.json", "Node.js"),
        ("pyproject.toml", "Python"),
        ("requirements.txt", "Python"),
        ("go.mod", "Go"),
        ("pom.xml", "Java / Maven"),
        ("build.gradle", "Gradle"),
        ("Gemfile", "Ruby"),
        ("composer.json", "PHP"),
    ];
    let mut technologies: Vec<&'static str> = checks
        .iter()
        .filter_map(|(name, label)| root.join(name).is_file().then_some(*label))
        .collect();

    // Read only dependency names from allowlisted manifests. Do not forward scripts, package
    // metadata, source text, environment files, or arbitrary project files to the provider.
    if let Some(package) = read_context_manifest(root, "package.json")
        && let Ok(value) = serde_json::from_str::<Value>(&package)
    {
        let dependency_sections = ["dependencies", "devDependencies", "peerDependencies"];
        let has_package = |name: &str| {
            dependency_sections.iter().any(|section| value[*section].get(name).is_some())
        };
        let frameworks = [
            ("three", "Three.js"),
            ("react", "React"),
            ("next", "Next.js"),
            ("vite", "Vite"),
            ("remotion", "Remotion"),
            ("svelte", "Svelte"),
            ("vue", "Vue"),
            ("@angular/core", "Angular"),
            ("electron", "Electron"),
            ("playwright", "Playwright"),
            ("@playwright/test", "Playwright"),
            ("puppeteer", "Puppeteer"),
        ];
        for (package, label) in frameworks {
            if has_package(package) && !technologies.contains(&label) {
                technologies.push(label);
            }
        }
    }

    if let Some(cargo) = read_context_manifest(root, "Cargo.toml") {
        let frameworks = [
            ("bevy", "Bevy"),
            ("tauri", "Tauri"),
            ("axum", "Axum"),
            ("actix-web", "Actix Web"),
            ("egui", "egui"),
            ("leptos", "Leptos"),
            ("dioxus", "Dioxus"),
            ("wgpu", "wgpu"),
            ("three-d", "three-d"),
        ];
        for (package, label) in frameworks {
            let prefix = format!("{package} ");
            let assignment = format!("{package}=");
            let declared = cargo.lines().any(|line| {
                let line = line.trim_start();
                line.starts_with(&prefix) || line.starts_with(&assignment)
            });
            if declared && !technologies.contains(&label) {
                technologies.push(label);
            }
        }
    }

    for manifest in ["pyproject.toml", "requirements.txt"] {
        if let Some(dependencies) = read_context_manifest(root, manifest) {
            let lower = dependencies.to_ascii_lowercase();
            let frameworks = [
                ("fastapi", "FastAPI"),
                ("django", "Django"),
                ("flask", "Flask"),
                ("torch", "PyTorch"),
                ("transformers", "Transformers"),
            ];
            for (package, label) in frameworks {
                let declared = lower.lines().any(|line| {
                    let line = line.trim_start();
                    line.starts_with(package)
                        && line.as_bytes().get(package.len()).is_none_or(|byte| {
                            matches!(*byte, b' ' | b'=' | b'<' | b'>' | b'[' | b'~')
                        })
                });
                if declared && !technologies.contains(&label) {
                    technologies.push(label);
                }
            }
        }
    }

    technologies
}


/// Immutable context captured at the moment the user opens settings or starts refinement.
pub(super) struct RefineContextSnapshot {
    directory: String,
    session_title: String,
    selected_model: String,
    selected_agent: String,
    guidance: String,
    recent_context: String,
    active_skill_context: Option<String>,
}

impl RefineContextSnapshot {
    pub(super) fn capture(s: &App) -> Self {
        let directory = s.composer_directory();
        let session_title = match &*s.route {
            Route::Session { id, .. } => s.session(id).map(|session| session.title.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        let selection = s.selection();
        Self {
            directory,
            session_title,
            selected_model: format!("{}/{}", selection.model.provider, selection.model.id),
            selected_agent: selection.agent.clone(),
            guidance: crate::wazi::badge(s),
            recent_context: adaptive::recent_conversation_context(s),
            active_skill_context: crate::wazi::refine_context(s),
        }
    }

    /// Perform allowlisted manifest reads on the worker and bound the exact context sent to the model.
    pub(super) fn build(self) -> String {
        let mut context = project_context(
            &self.directory,
            &self.session_title,
            &self.selected_model,
            &self.selected_agent,
            &self.guidance,
        );
        if !self.recent_context.trim().is_empty() {
            context.push_str("\nRecent conversation (bounded excerpts):\n");
            context.push_str(&self.recent_context);
        }
        if let Some(skill) = self.active_skill_context.as_deref().filter(|value| !value.trim().is_empty()) {
            context.push_str("\nActive skill guidance (selected for this request):\n");
            context.push_str(skill);
        }
        adaptive::truncate_utf8(&context, adaptive::MAX_ADAPTIVE_CONTEXT_BYTES).to_owned()
    }
}


