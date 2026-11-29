//! Reversible placeholder store: same value -> same placeholder across runs.
//! Contains plaintext originals, so the file is written 0600.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

pub static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[A-Z]+_\d+\]").unwrap());

#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    /// original -> placeholder
    values: BTreeMap<String, String>,
    counters: BTreeMap<String, u32>,
    #[serde(skip)]
    path: PathBuf,
}

impl Store {
    fn file(dir: &Path) -> PathBuf {
        dir.join("map.json")
    }

    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        let path = Self::file(dir);
        let mut st: Store = match fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(_) => Store::default(),
        };
        st.path = path;
        Ok(st)
    }

    pub fn reset(dir: &Path) -> anyhow::Result<()> {
        let _ = fs::remove_file(Self::file(dir));
        Ok(())
    }

    pub fn placeholder(&mut self, kind: &str, value: &str) -> String {
        if let Some(p) = self.values.get(value) {
            return p.clone();
        }
        let n = self.counters.entry(kind.to_string()).or_insert(0);
        *n += 1;
        let p = format!("[{kind}_{n}]");
        self.values.insert(value.to_string(), p.clone());
        p
    }

    pub fn restore(&self, text: &str) -> String {
        let rev: BTreeMap<&str, &str> = self.values.iter().map(|(v, p)| (p.as_str(), v.as_str())).collect();
        PLACEHOLDER
            .replace_all(text, |c: &regex::Captures| rev.get(&c[0]).copied().unwrap_or(&c[0]).to_string())
            .into_owned()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        if let Some(d) = self.path.parent() {
            fs::create_dir_all(d)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}
