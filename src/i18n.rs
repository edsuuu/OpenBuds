//! Texts the user sees (UI and error messages) from `locales/<language>.toml`, built in, picked by the
//! system language or `--lang`. A key missing there falls back to English, then to the key itself.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

const LOCALES: [(&str, &str); 2] = [("en", include_str!("../locales/en.toml")), ("pt-BR", include_str!("../locales/pt-BR.toml"))];

static TEXTS: OnceLock<HashMap<String, String>> = OnceLock::new();

pub fn init(forced: Option<&str>) {
    let wanted = forced.map(str::to_string).or_else(sys_locale::get_locale).unwrap_or_default();
    let mut texts = load("en");
    if let Some(file) = pick(&wanted) {
        texts.extend(load(file));
    }
    let _ = TEXTS.set(texts);
}

pub fn t(key: &str) -> String {
    TEXTS.get().and_then(|m| m.get(key)).cloned().unwrap_or_else(|| key.to_string())
}

/// `t`, or nothing when the key is not in any language (optional texts, like hints).
pub fn maybe(key: &str) -> Option<String> {
    TEXTS.get().and_then(|m| m.get(key)).cloned()
}

/// `t` with its `{name}` placeholders filled in.
pub fn tf(key: &str, args: &[(&str, &dyn Display)]) -> String {
    args.iter().fold(t(key), |s, (name, value)| s.replace(&format!("{{{name}}}"), &value.to_string()))
}

/// `pt-BR` → pt-BR; otherwise any locale of the same language (pt-PT → pt-BR).
fn pick(wanted: &str) -> Option<&'static str> {
    // Linux hands out "pt_BR.UTF-8"
    let wanted = wanted.split('.').next().unwrap_or_default().replace('_', "-");
    let language = |s: &str| s.split('-').next().unwrap_or_default().to_ascii_lowercase();
    let names = LOCALES.map(|(name, _)| name);
    names
        .into_iter()
        .find(|n| n.eq_ignore_ascii_case(&wanted))
        .or_else(|| names.into_iter().find(|n| language(n) == language(&wanted)))
}

/// Reads a locale into flat keys: `[tab] sound` → `tab.sound`.
fn load(name: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let text = LOCALES.iter().find(|(n, _)| *n == name).map_or("", |(_, text)| text);
    match toml::from_str::<toml::Table>(text) {
        Ok(table) => flatten("", &table, &mut out),
        Err(e) => eprintln!("{name}: {e}"),
    }
    out
}

fn flatten(prefix: &str, table: &toml::Table, out: &mut HashMap<String, String>) {
    for (k, v) in table {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v {
            toml::Value::String(s) => {
                out.insert(key, s.clone());
            }
            toml::Value::Table(t) => flatten(&key, t, out),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_language_and_falls_back() {
        assert_eq!(pick("pt_BR.UTF-8"), Some("pt-BR"));
        assert_eq!(pick("pt-PT"), Some("pt-BR"));
        assert_eq!(pick("en-US"), Some("en"));
        assert_eq!(pick("ja-JP"), None);
        init(Some("pt-BR"));
        assert_eq!(t("tab.sound"), "Som");
        assert_eq!(tf("app.install_update", &[("version", &"1.2.3")]), "Atualizar para a 1.2.3");
        assert_eq!(t("no.such.key"), "no.such.key");
    }

    #[test]
    fn every_language_has_every_key() {
        let keys = |name| {
            let mut k: Vec<String> = load(name).into_keys().collect();
            k.sort();
            assert!(!k.is_empty());
            k
        };
        assert_eq!(keys("pt-BR"), keys("en"));
    }
}
