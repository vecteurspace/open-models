//! Reads named inputs. Every refusal is one sentence that names the input.

use serde_json::{Map, Value};
use std::cell::RefCell;
use std::fmt::Display;

/// What a function of this package returns.
pub type Answer<T> = Result<T, String>;

/// The inputs under one name. Each read is noted, so that [`Fields::done`] can refuse the names that nothing reads.
#[derive(Debug)]
pub struct Fields<'a> {
    map: &'a Map<String, Value>,
    path: String,
    read: RefCell<Vec<&'static str>>,
}

impl<'a> Fields<'a> {
    /// Reads `value`, which must be a set of named inputs.
    pub fn new(value: &'a Value, path: &str) -> Answer<Self> {
        match value {
            Value::Object(map) => Ok(Self { map, path: path.to_owned(), read: RefCell::default() }),
            _ => Err(format!("{path} must be a set of named inputs.")),
        }
    }

    /// The full name of an input, as the caller would write it.
    pub fn name(&self, key: &str) -> String {
        if self.path.is_empty() {
            key.to_owned()
        } else {
            format!("{}.{key}", self.path)
        }
    }

    /// The value, or nothing when it is absent or None.
    pub fn get(&self, key: &'static str) -> Option<&'a Value> {
        self.read.borrow_mut().push(key);
        self.map.get(key).filter(|v| !v.is_null())
    }

    /// All that was given but some inputs: `"loads"`, or `"array.power_w"` of a part.
    pub fn without(&self, keys: &[&str]) -> String {
        let mut map = self.map.clone();
        for key in keys {
            match key.split_once('.') {
                None => drop(map.remove(*key)),
                Some((part, last)) => drop(map.get_mut(part).and_then(Value::as_object_mut).and_then(|part| part.remove(last))),
            }
        }
        Value::Object(map).to_string()
    }

    fn need(&self, key: &'static str) -> Answer<&'a Value> {
        self.get(key).ok_or_else(|| format!("{} is missing.", self.name(key)))
    }

    /// A number from `low` to `high`, or nothing.
    pub fn maybe(&self, key: &'static str, low: f64, high: f64) -> Answer<Option<f64>> {
        self.get(key).map(|v| number(v, &self.name(key), low, high)).transpose()
    }

    /// A number from `low` to `high`, `default` when absent.
    pub fn or(&self, key: &'static str, default: f64, low: f64, high: f64) -> Answer<f64> {
        Ok(self.maybe(key, low, high)?.unwrap_or(default))
    }

    /// A number from `low` to `high`.
    pub fn num(&self, key: &'static str, low: f64, high: f64) -> Answer<f64> {
        number(self.need(key)?, &self.name(key), low, high)
    }

    /// A whole number from `low` to `high`, `default` when absent.
    pub fn count(&self, key: &'static str, default: Option<usize>, low: usize, high: usize) -> Answer<usize> {
        let value = match (self.get(key), default) {
            (None, Some(n)) => return Ok(n),
            (None, None) => return Err(format!("{} is missing.", self.name(key))),
            (Some(v), _) => number(v, &self.name(key), low as f64, high as f64)?,
        };
        if value.fract().abs() > 0.0 {
            return Err(format!("{} must be a whole number, not {value}.", self.name(key)));
        }
        Ok(value as usize)
    }

    /// Yes or no, `default` when absent.
    pub fn flag(&self, key: &'static str, default: bool) -> Answer<bool> {
        self.get(key).map_or(Ok(default), |v| v.as_bool().ok_or_else(|| format!("{} must be true or false.", self.name(key))))
    }

    /// Text, or nothing.
    pub fn text(&self, key: &'static str) -> Answer<Option<&'a str>> {
        self.get(key).map(|v| v.as_str().ok_or_else(|| format!("{} must be text.", self.name(key)))).transpose()
    }

    /// One of the named choices, the first when absent.
    pub fn choice<T: Copy>(&self, key: &'static str, choices: &[(&str, T)]) -> Answer<T> {
        let Some(given) = self.text(key)? else { return Ok(choices[0].1) };
        choices.iter().find(|(name, _)| *name == given).map(|(_, v)| *v).ok_or_else(|| {
            let names: Vec<_> = choices.iter().map(|(name, _)| format!("\"{name}\"")).collect();
            format!("{} must be {}, not \"{given}\".", self.name(key), names.join(" or "))
        })
    }

    /// A list, empty when absent.
    pub fn list(&self, key: &'static str) -> Answer<&'a [Value]> {
        self.get(key).map_or(Ok(&[][..]), |v| v.as_array().map(Vec::as_slice).ok_or_else(|| format!("{} must be a list.", self.name(key))))
    }

    /// Each entry of a list as named inputs of their own.
    pub fn each(&self, key: &'static str) -> Answer<Vec<Fields<'a>>> {
        self.list(key)?.iter().enumerate().map(|(i, v)| Fields::new(v, &format!("{}[{i}]", self.name(key)))).collect()
    }

    /// The inputs of a part, or nothing.
    pub fn part(&self, key: &'static str) -> Answer<Option<Fields<'a>>> {
        self.get(key).map(|v| Fields::new(v, &self.name(key))).transpose()
    }

    /// Rows of `N` numbers.
    pub fn rows<const N: usize>(&self, key: &'static str) -> Answer<Vec<[f64; N]>> {
        self.list(key)?.iter().enumerate().map(|(i, v)| row(v, &format!("{}[{i}]", self.name(key)))).collect()
    }

    /// One row of two numbers, or nothing.
    pub fn pair(&self, key: &'static str) -> Answer<Option<[f64; 2]>> {
        self.get(key).map(|v| row(v, &self.name(key))).transpose()
    }

    /// Refuses the inputs that nothing has read.
    pub fn done(&self) -> Answer<()> {
        let read = self.read.borrow();
        match self.map.keys().find(|key| !read.contains(&key.as_str())) {
            None => Ok(()),
            Some(key) => {
                let mut known = read.clone();
                known.sort_unstable();
                known.dedup();
                Err(format!("{} is not an input here. The inputs are {}.", self.name(key), known.join(", ")))
            }
        }
    }
}

fn round(limit: f64) -> impl Display {
    if limit.abs() >= 1e6 || (limit.abs() < 1e-3 && limit.abs() > 0.0) {
        format!("{limit:e}")
    } else {
        format!("{limit}")
    }
}

/// One number from `low` to `high`.
pub fn number(value: &Value, name: &str, low: f64, high: f64) -> Answer<f64> {
    let n = value.as_f64().ok_or_else(|| format!("{name} must be a number."))?;
    if (low..=high).contains(&n) {
        Ok(n)
    } else if high.is_infinite() {
        Err(format!("{name} must be at least {}, not {}.", round(low), round(n)))
    } else {
        Err(format!("{name} must lie between {} and {}, not {}.", round(low), round(high), round(n)))
    }
}

/// A row of `N` numbers.
pub fn row<const N: usize>(value: &Value, name: &str) -> Answer<[f64; N]> {
    let items = value.as_array().filter(|a| a.len() == N).ok_or_else(|| format!("{name} must be a list of {N} numbers."))?;
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item.as_f64().ok_or_else(|| format!("{name} must be a list of {N} numbers."))?;
    }
    Ok(out)
}

/// A latitude and a longitude.
pub fn place(value: &Value, name: &str) -> Answer<[f64; 2]> {
    let at: [f64; 2] = row(value, name)?;
    if at[0].abs() > 90.0 || at[1].abs() > 360.0 {
        return Err(format!("{name} must be [latitude, longitude] in degrees, not [{}, {}].", at[0], at[1]));
    }
    Ok(at)
}
