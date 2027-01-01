import { readFileSync } from "node:fs";

const limits = {
  "apps/desktop/src/refine.rs": 800,
  "apps/desktop/src/refine/adaptive.rs": 800,
  "apps/desktop/src/refine/context.rs": 800,
  "apps/desktop/src/refine/provider.rs": 800,
  "apps/desktop/src/refine/settings.rs": 800,
};
const files = new Map();
let failures = 0;
function check(ok, label) {
  if (ok) console.log(`PASS  ${label}`);
  else { console.error(`FAIL  ${label}`); failures += 1; }
}
function read(path) {
  try { return readFileSync(path, "utf8"); }
  catch (error) { check(false, `${path} readable: ${error.message}`); return ""; }
}
for (const [path, max] of Object.entries(limits)) {
  const content = read(path);
  files.set(path, content);
  const lines = content.split(/\r?\n/).length;
  check(lines <= max, `${path} <= ${max} lines (found ${lines})`);
  check(!/^\s*#\[(?:test|cfg\s*\([^)]*\btest\b)/m.test(content), `${path} contains no forbidden test code`);
}
const main = files.get("apps/desktop/src/refine.rs") ?? "";
const adaptive = files.get("apps/desktop/src/refine/adaptive.rs") ?? "";
const context = files.get("apps/desktop/src/refine/context.rs") ?? "";
const provider = files.get("apps/desktop/src/refine/provider.rs") ?? "";
const settings = files.get("apps/desktop/src/refine/settings.rs") ?? "";
const roles = read("features/settings/src/pages/roles.rs");
const models = read("features/settings/src/pages/models.rs");
const staleStart = main.indexOf("if snapshot.original == snapshot.refined || s.composer.text != snapshot.refined");
const staleEnd = main.indexOf("let original = snapshot.original.clone();", staleStart);
const staleUndo = staleStart >= 0 && staleEnd > staleStart ? main.slice(staleStart, staleEnd) : "";
check(
  staleUndo.includes("s.composer_ext.refine.invalidate(&scope);")
    && staleUndo.includes("return false;")
    && !staleUndo.includes("return true;"),
  "stale Undo allows same-click refinement",
);
check(/run_strategy\(&config, prompt, primary_key, secondary_key, &prompt_for_request\)/.test(main), "original prompt passed to provider validation");
check(
  /use self::context::RefineContextSnapshot;/.test(main)
    && /use self::provider::run_strategy;/.test(main)
    && /pub\(super\) use self::settings::settings_card;/.test(main),
  "refine submodules are explicitly imported relative to the refine module",
);
check(/fn checked_completion/.test(provider) && (provider.match(/checked_completion\(/g) ?? []).length >= 5, "primary/fallback/race validate candidates before acceptance");
check(/numeric_markers\(original\) != numeric_markers\(refined\)/.test(adaptive) && /fn numeric_markers/.test(adaptive), "numeric and written-out quantities are protected");
check(adaptive.includes("replace('’',") && adaptive.includes('"fix"') && adaptive.includes('"improve"') && adaptive.includes('"optimize"'), "custom instruction parser handles apostrophes and common verbs");
check(
  adaptive.includes('"dont"')
    && adaptive.includes('"cant"')
    && adaptive.includes('"mustnt"'),
  "apostrophe-free negative contractions such as dont retain their constraint",
);
check(adaptive.includes("let normalized_text = text.replace('’',"),
  "curly-apostrophe negative constraints are normalized");
check(
  /\["only", "just", "solely", "exclusively", "merely", "simply"/.test(adaptive),
  "just/merely/simply constraints are treated as equivalent",
);
check(
  /\["do not", "don't", "dont", "never", "avoid", "refrain from", "instead of"/.test(adaptive),
  "negative constraints accept common avoid/refrain/instead-of paraphrases",
);
check(
  /if task_phrase && !prior_boundary && !marker_separator/.test(adaptive),
  "explicit custom-instruction separators override task-noun ambiguity",
);
check(adaptive.includes("Combine written compound numbers") && adaptive.includes("canonical_number(value)"),
  "compound number words preserve counts");
check(
  adaptive.includes("fn is_percent_word") && adaptive.includes("value /= 100.0"),
  "equivalent fractions and percentages such as half and 50% normalize to the same value",
);
check(/replace_text_recorded\(refined\.clone\(\)\)/.test(main) && /replace_text_recorded\(original\)/.test(main), "prompt apply and Undo use the composer's recorded composer API");
check(/fn refine_settings_row/.test(roles) && /pub fn title_model_section/.test(roles) && /refine_settings_section/.test(roles) && /super::roles::title_model_section/.test(models) && /super::roles::refine_settings_section/.test(models), "Refine settings are wired into Settings > Models in both roles modes");
check(/Test & save/.test(settings) && /Fetch models/.test(settings) && /Strategy::Fallback/.test(provider) && /Strategy::Race/.test(provider), "provider discovery, key test/save, fallback and race controls remain");
check(
  /struct RefineContextSnapshot/.test(context)
    && /Recent conversation \(bounded excerpts\)/.test(context)
    && /Active skill guidance \(selected for this request\)/.test(context)
    && /adaptive::truncate_utf8/.test(context)
    && /context_snapshot\.map\(RefineContextSnapshot::build\)/.test(main)
    && /state\.context_preview\.clone\(\)/.test(settings)
    && /RefineContextSnapshot::capture\(s\)/.test(settings + main),
  "Settings preview displays the same bounded context snapshot sent to the provider",
);
check(/status_toast::fail/.test(main + settings) && !/status_toast::(?:say|success)\s*\(/.test(main + settings), "only error notifications are emitted");

check(
  settings.includes("pub(crate) fn settings_card(")
    && main.includes("pub(super) use self::settings::settings_card;")
    && !main.includes("let k = kit(p);"),
  "settings card is re-exportable and toolbar has no unused local",
);
check(
  !main.includes("scroller::scroller")
    && !main.includes("widgets::{self, DialogKind")
    && !main.includes("SelectAppearance")
    && !main.includes("TextInput")
    && settings.includes("scroller::scroller")
    && settings.includes("SelectAppearance"),
  "UI imports are owned by the split module that uses them",
);
const forgetStart = settings.indexOf("fn forget_keys(");
const forgetEnd = settings.indexOf("pub(super) fn settings_card(", forgetStart);
const forgetKeys = forgetStart >= 0 && forgetEnd > forgetStart ? settings.slice(forgetStart, forgetEnd) : "";
check(
  forgetKeys.includes("secrets::delete_in")
    && forgetKeys.includes("primary_delete_ok")
    && forgetKeys.includes("secondary_delete_ok")
    && forgetKeys.includes("state.primary_has_key = primary_has_key;")
    && forgetKeys.includes("state.secondary_has_key = secondary_has_key;")
    && forgetKeys.includes("status_toast::fail"),
  "Forget saved keys confirms deletion and retains key state on failure",
);
if (failures) { console.error(`Refinement checks failed: ${failures}`); process.exitCode = 1; }
else console.log("Refinement source checks: all passed");
