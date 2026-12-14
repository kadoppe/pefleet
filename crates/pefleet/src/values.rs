//! Reading settings: each is a text under its name. An error names the setting, because a person has to find it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

/// The settings with their defaults. One that is missing counts as empty.
#[derive(Clone, Copy)]
pub struct Values<'a>(pub &'a BTreeMap<String, OsString>);

impl Values<'_> {
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.get(name).map(PathBuf::from).unwrap_or_default()
    }

    pub fn text(&self, name: &str) -> String {
        let value = self.0.get(name).map(|value| value.to_string_lossy());
        value.unwrap_or_default().into_owned()
    }

    pub fn on(&self, name: &str) -> bool {
        self.text(name) == "1"
    }

    fn not_a_number(&self, name: &str) -> String {
        format!("invalid {name}: {} (a number is needed)", self.text(name))
    }

    pub fn number(&self, name: &str) -> Result<i64, String> {
        let number = self.text(name).trim().parse();
        number.map_err(|_| self.not_a_number(name))
    }

    /// A negative number counts as 0.
    pub fn count<T: TryFrom<i64>>(&self, name: &str) -> Result<T, String> {
        let number = self.number(name)?.max(0);
        T::try_from(number).map_err(|_| self.not_a_number(name))
    }

    /// Names and numbers, such as `suite=2`, separated by blanks
    pub fn places(&self, name: &str) -> Result<BTreeMap<String, NonZeroUsize>, String> {
        let text = self.text(name);
        let mut places = BTreeMap::new();
        for word in text.split_whitespace() {
            let given = word
                .split_once('=')
                .filter(|(resource, _)| !resource.is_empty());
            let given = given.and_then(|(resource, n)| Some((resource, n.parse().ok()?)));
            // A name that is there twice has two numbers, and nobody can say which one is meant.
            let new =
                given.is_some_and(|(resource, n)| places.insert(resource.into(), n).is_none());
            if !new {
                return Err(format!(
                    "invalid {name}: {text} (resources with a number from 1 are needed, each of them once, such as suite=2)"
                ));
            }
        }
        Ok(places)
    }

    /// May have a fraction, as for `sleep`
    pub fn seconds(&self, name: &str) -> Result<Duration, String> {
        let seconds = self.text(name).trim().parse().ok();
        let seconds = seconds.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        seconds.ok_or_else(|| self.not_a_number(name))
    }
}
