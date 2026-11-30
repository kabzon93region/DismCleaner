//! Features ("Компоненты Windows") and capabilities ("Возможности по запросу").
//!
//! Listing goes through `dism.exe` first and falls back to `DismApi.dll`. The API
//! is the documented path and the original uses it, but it needs a session, and a
//! session is exactly what fails on some machines (see `docs/22-features.md`).
//! The command line tool reports the same information and keeps working there.

use crate::{dism, dism_cli};

/// State of a feature or capability — the words `dism.exe` prints.
pub use crate::dism_cli::State;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub state: State,
}

/// Where the list came from, for the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `dism.exe` command line.
    Cli,
    /// `DismApi.dll`.
    Api,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Cli => "dism.exe",
            Source::Api => "DISM API",
        }
    }
}

fn from_cli(items: Vec<dism_cli::Feature>) -> Vec<Item> {
    let mut out: Vec<Item> = items
        .into_iter()
        .map(|f| Item {
            name: f.name,
            state: f.state,
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn from_api(raw: Vec<(String, i32)>) -> Vec<Item> {
    let mut out: Vec<Item> = raw
        .into_iter()
        .map(|(name, state)| Item {
            name,
            state: api_state(state),
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// DISM API state numbers → the same words the command line prints.
fn api_state(raw: i32) -> State {
    match raw {
        4 => State::Enabled,
        0 => State::Disabled,
        3 => State::Disabled,
        2 => State::PayloadRemoved,
        1 => State::DisablePending,
        5 => State::EnablePending,
        other => State::Unknown(crate::tf!("состояние {0}", format!("{:}", other))),
    }
}

/// Feature list for the running OS.
pub fn features() -> Result<(Vec<Item>, Source), String> {
    let cli_error = match dism_cli::features() {
        Ok(items) if !items.is_empty() => return Ok((from_cli(items), Source::Cli)),
        Ok(_) => crate::tr!("dism.exe вернул пустой список").to_string(),
        Err(e) => e,
    };
    match dism::with_session(|s| s.features()) {
        Ok(raw) if !raw.is_empty() => Ok((from_api(raw), Source::Api)),
        Ok(_) => Err(crate::tf!("{0}; DISM API тоже вернул пустой список", format!("{:}", cli_error))),
        Err(api_error) => Err(format!("{cli_error}; {api_error}")),
    }
}

/// Capability list for the running OS.
pub fn capabilities() -> Result<(Vec<Item>, Source), String> {
    let cli_error = match dism_cli::capabilities() {
        Ok(items) if !items.is_empty() => return Ok((from_cli(items), Source::Cli)),
        Ok(_) => crate::tr!("dism.exe вернул пустой список").to_string(),
        Err(e) => e,
    };
    match dism::with_session(|s| s.capabilities()) {
        Ok(raw) if !raw.is_empty() => Ok((from_api(raw), Source::Api)),
        Ok(_) => Err(crate::tf!("{0}; DISM API тоже вернул пустой список", format!("{:}", cli_error))),
        Err(api_error) => Err(format!("{cli_error}; {api_error}")),
    }
}

/// Count items by state, for the summary line.
pub fn summary(items: &[Item]) -> (usize, usize, usize) {
    let enabled = items.iter().filter(|i| i.state.is_on()).count();
    let pending = items
        .iter()
        .filter(|i| {
            matches!(
                i.state,
                State::EnablePending | State::DisablePending
            )
        })
        .count();
    (items.len(), enabled, pending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_states_map_to_words() {
        assert_eq!(api_state(4), State::Enabled);
        assert_eq!(api_state(0), State::Disabled);
        assert_eq!(api_state(2), State::PayloadRemoved);
        assert!(matches!(api_state(99), State::Unknown(_)));
    }

    #[test]
    fn summary_counts_states() {
        let items = vec![
            Item { name: "a".into(), state: State::Enabled },
            Item { name: "b".into(), state: State::Disabled },
            Item { name: "c".into(), state: State::EnablePending },
        ];
        assert_eq!(summary(&items), (3, 2, 1));
    }

    /// Loading must either work or return a readable error, never panic.
    #[test]
    fn listing_degrades_gracefully() {
        match features() {
            Ok((items, source)) => {
                println!("{} вернул {} компонентов", source.label(), items.len());
                assert!(!items.is_empty());
            }
            Err(e) => {
                println!("DISM недоступен: {e}");
                assert!(!e.is_empty());
            }
        }
    }
}
