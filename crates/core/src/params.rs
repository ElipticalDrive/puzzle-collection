//! Puzzle parameters: a schema the client renders as a form, and a
//! `key=value,key=value` text form used in URLs.

#[derive(Clone, Copy)]
pub enum Kind {
    Int {
        min: i64,
        max: i64,
    },
    /// One of a fixed list of names; the value is the index.
    Choice(&'static [&'static str]),
}

pub struct ParamSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub default: i64,
    /// Added after the puzzle's seeds and saves existed: see [`Params::stable`].
    pub added: bool,
    /// Added after saves had [`Params::kept`]: see [`ParamSpec::unsaid`].
    pub unsaid: bool,
    /// The key this went by before, and what was added to its value there: see [`ParamSpec::was`].
    pub was: Option<(&'static str, i64)>,
}

impl ParamSpec {
    pub const fn int(key: &'static str, label: &'static str, min: i64, max: i64, default: i64) -> Self {
        ParamSpec { key, label, kind: Kind::Int { min, max }, default, added: false, unsaid: false, was: None }
    }

    pub const fn choice(key: &'static str, label: &'static str, names: &'static [&'static str], default: i64) -> Self {
        ParamSpec { key, label, kind: Kind::Choice(names), default, added: false, unsaid: false, was: None }
    }

    /// Mark a parameter that came after the puzzle did.
    pub const fn added(mut self) -> Self {
        self.added = true;
        self
    }

    /// Mark an added parameter that saved games do not name either while it has
    /// its default, so that they stay what they were to the byte.
    pub const fn unsaid(mut self) -> Self {
        self.unsaid = true;
        self
    }

    /// Mark a number that used to be written `key` = its value + `more`. Texts
    /// with the old key are still read; seeds and saves go on having it.
    pub const fn was(mut self, key: &'static str, more: i64) -> Self {
        self.was = Some((key, more));
        self
    }
}

#[derive(Clone)]
pub struct Params {
    spec: &'static [ParamSpec],
    vals: Vec<i64>,
}

impl Params {
    /// Parse a parameter string. Missing keys take their defaults and
    /// out-of-range numbers are clamped; unknown keys are an error.
    pub fn parse(spec: &'static [ParamSpec], text: &str) -> Result<Params, String> {
        let mut vals: Vec<i64> = spec.iter().map(|s| s.default).collect();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=').ok_or_else(|| format!("expected key=value, got '{part}'"))?;
            let (key, value) = (key.trim(), value.trim());
            let old = |s: &ParamSpec| s.was.is_some_and(|(was, _)| was == key);
            let i = spec.iter().position(|s| s.key == key || old(s));
            let i = i.ok_or_else(|| format!("unknown parameter '{key}'"))?;
            let more = spec[i].was.filter(|_| old(&spec[i])).map_or(0, |(_, more)| more);
            vals[i] = match spec[i].kind {
                Kind::Int { min, max } => value
                    .parse::<i64>()
                    .map_err(|_| format!("'{value}' is not a number (parameter '{key}')"))?
                    .saturating_sub(more)
                    .clamp(min, max),
                Kind::Choice(names) => match names.iter().position(|n| *n == value) {
                    Some(k) => k as i64,
                    None => return Err(format!("'{value}' is not a valid choice for '{key}'")),
                },
            };
        }
        Ok(Params { spec, vals })
    }

    /// The value of `key`. Panics if the puzzle has no such parameter.
    pub fn get(&self, key: &str) -> i64 {
        let i = self.spec.iter().position(|s| s.key == key).expect("parameter exists");
        self.vals[i]
    }

    /// Replace the value of `key`, for [`crate::Puzzle::adjust`].
    pub fn set(&mut self, key: &str, value: i64) {
        let i = self.spec.iter().position(|s| s.key == key).expect("parameter exists");
        self.vals[i] = value;
    }

    pub fn usize(&self, key: &str) -> usize {
        self.get(key) as usize
    }

    pub fn encode(&self) -> String {
        self.text(false, false)
    }

    /// [`Params::encode`] with the keys there were before ([`ParamSpec::was`]):
    /// what a saved game says, so that saves and links made from them go on
    /// saying the same.
    pub fn kept(&self) -> String {
        self.text(true, false)
    }

    /// [`Params::encode`] without the added parameters that have their default:
    /// what seeds the generator and names a saved game, so that a parameter
    /// added to a puzzle changes neither for those that do not use it.
    pub fn stable(&self) -> String {
        self.text(true, true)
    }

    fn text(&self, old_keys: bool, sparse: bool) -> String {
        let mut out = String::new();
        for (s, v) in self.spec.iter().zip(&self.vals) {
            if (sparse && s.added || old_keys && s.unsaid) && *v == s.default {
                continue;
            }
            if !out.is_empty() {
                out.push(',');
            }
            let (key, more) = s.was.filter(|_| old_keys).unwrap_or((s.key, 0));
            out.push_str(key);
            out.push('=');
            match s.kind {
                Kind::Int { .. } => out.push_str(&(v + more).to_string()),
                Kind::Choice(names) => out.push_str(names[*v as usize]),
            }
        }
        out
    }
}
