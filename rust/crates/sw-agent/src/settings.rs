//! What a person set up for the agent, in `<home>/agent.json`: the providers they added beside the
//! presets, and the provider and model they chose. No key or other secret is ever written here.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{http, presets, Provider};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// Providers the person added. The presets are not in this list.
    pub added: Vec<Provider>,
    /// The chosen provider's name and model id.
    pub chosen: Option<(String, String)>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("agent.json")
}

impl Settings {
    /// What is on disk; nothing set up when there is no file. A file that cannot be read as
    /// settings is an error, not an empty start, so it is never silently overwritten.
    pub fn load(home: &Path) -> Result<Settings, String> {
        let path = file(home);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let bad = || format!("{} is not agent settings; fix or remove it", path.display());
        let v: Value = serde_json::from_str(&text).map_err(|_| bad())?;
        let mut settings = Settings::default();
        for p in v["providers"].as_array().ok_or_else(bad)? {
            let name = p["name"].as_str().ok_or_else(bad)?;
            settings.add(name, p["base"].as_str().ok_or_else(bad)?).map_err(|_| bad())?;
            // files from before 2026-12-11 have neither: off, no pictures
            let added = settings.added.last_mut().expect("just added");
            added.on = p["on"].as_bool().unwrap_or(false);
            added.pictures = p["pictures"].as_bool().unwrap_or(false);
        }
        if let (Some(provider), Some(model)) = (v["provider"].as_str(), v["model"].as_str()) {
            settings.chosen = Some((provider.into(), model.into()));
        }
        Ok(settings)
    }

    pub fn save(&self, home: &Path) -> Result<(), String> {
        let v = json!({
            "providers": self.added.iter().map(|p| json!({"name": p.name, "base": p.base, "on": p.on, "pictures": p.pictures})).collect::<Vec<_>>(),
            "provider": self.chosen.as_ref().map(|c| &c.0),
            "model": self.chosen.as_ref().map(|c| &c.1),
        });
        let (path, part) = (file(home), home.join(".agent.json.part"));
        let text = serde_json::to_string_pretty(&v).expect("plain JSON") + "\n";
        std::fs::write(&part, text).and_then(|_| std::fs::rename(&part, &path)).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// The presets, then what the person added.
    pub fn providers(&self) -> Vec<Provider> {
        presets().into_iter().chain(self.added.iter().cloned()).collect()
    }

    pub fn provider(&self, name: &str) -> Option<Provider> {
        self.providers().into_iter().find(|p| p.name == name)
    }

    /// Add a provider. Refuses a name already taken and an address this build cannot reach.
    pub fn add(&mut self, name: &str, base: &str) -> Result<(), String> {
        let (name, base) = (name.trim(), base.trim());
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err("give the provider a name of 1 to 40 characters".into());
        }
        if self.provider(name).is_some() {
            return Err(format!("there is already a provider named {name}"));
        }
        http::split(base)?;
        self.added.push(Provider::new(name, base.trim_end_matches('/')));
        Ok(())
    }

    /// Take away a provider the person added. A preset stays.
    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        let at = self.added.iter().position(|p| p.name == name).ok_or_else(|| format!("{name} is not a provider you added"))?;
        self.added.remove(at);
        if self.chosen.as_ref().is_some_and(|c| c.0 == name) {
            self.chosen = None;
        }
        Ok(())
    }

    /// A provider on another machine that the person added: only those have switches.
    fn elsewhere(&mut self, name: &str) -> Result<&mut Provider, String> {
        let p = self.added.iter_mut().find(|p| p.name == name).ok_or_else(|| format!("{name} is not a provider you added"))?;
        if p.local() {
            return Err(format!("{name} is on this computer: it needs no switch"));
        }
        Ok(p)
    }

    /// Switch a provider on another machine on or off. Off, nothing is sent to it, not even a request for its models.
    pub fn switch(&mut self, name: &str, on: bool) -> Result<(), String> {
        self.elsewhere(name)?.on = on;
        Ok(())
    }

    /// Allow pictures to go to a provider on another machine, or stop them.
    pub fn allow_pictures(&mut self, name: &str, allow: bool) -> Result<(), String> {
        self.elsewhere(name)?.pictures = allow;
        Ok(())
    }

    pub fn choose(&mut self, provider: &str, model: &str) -> Result<(), String> {
        if self.provider(provider).is_none() {
            return Err(format!("there is no provider named {provider}"));
        }
        if model.trim().is_empty() {
            return Err("choose a model".into());
        }
        self.chosen = Some((provider.into(), model.into()));
        Ok(())
    }
}
