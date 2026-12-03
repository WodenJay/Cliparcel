const MAX_NAME_LEN: usize = 64;

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_LEN && name.bytes().all(name_byte)
}

fn name_byte(byte: u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-')
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Pass,
    Keep,
    Complete(String),
    Replace,
}

pub(crate) fn decide(prefix: &str, names: impl IntoIterator<Item = impl AsRef<str>>) -> Decision {
    if !valid_name(prefix) {
        return Decision::Pass;
    }
    let mut common: Option<String> = None;
    for name in names {
        let name = name.as_ref();
        if name == prefix {
            return Decision::Replace;
        }
        let Some(suffix) = name.strip_prefix(prefix).filter(|_| valid_name(name)) else {
            continue;
        };
        match &mut common {
            Some(common) => {
                let len = common
                    .bytes()
                    .zip(suffix.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                common.truncate(len);
            }
            None => common = Some(suffix.to_owned()),
        }
    }
    match common {
        None => Decision::Pass,
        Some(suffix) if suffix.is_empty() => Decision::Keep,
        Some(suffix) => Decision::Complete(suffix),
    }
}

#[derive(Default)]
pub(crate) struct Candidate(Option<String>);

impl Candidate {
    pub(crate) fn typed(&mut self, c: char) {
        match c {
            ':' => self.0 = Some(String::new()),
            c if c.is_ascii() && name_byte(c as u8) => match &mut self.0 {
                Some(name) if name.len() < MAX_NAME_LEN => name.push(c),
                _ => self.clear(),
            },
            _ => self.clear(),
        }
    }

    pub(crate) fn backspace(&mut self) {
        if let Some(name) = &mut self.0
            && name.pop().is_none()
        {
            self.clear();
        }
    }

    pub(crate) fn resume(&mut self, mut name: String, suffix: &str) {
        name.push_str(suffix);
        self.0 = Some(name);
    }

    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }

    pub(crate) fn tab(&mut self) -> Option<String> {
        self.0.take().filter(|name| !name.is_empty())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_wins_and_otherwise_only_the_common_prefix_grows() {
        use super::{Decision, decide};

        assert_eq!(
            decide("rev", ["revised", "review"]),
            Decision::Complete("i".into())
        );
        assert_eq!(decide("revi", ["revised", "review"]), Decision::Keep);
        assert_eq!(decide("review", ["reviewer", "review"]), Decision::Replace);
        assert_eq!(decide("other", ["review"]), Decision::Pass);
        assert_eq!(decide("", ["review"]), Decision::Pass);
    }

    #[test]
    fn backspace_corrects_a_name_but_removing_the_colon_ends_it() {
        use super::Candidate;

        let mut candidate = Candidate::default();
        for c in ":rex".chars() {
            candidate.typed(c);
        }
        candidate.backspace();
        candidate.typed('v');
        assert_eq!(candidate.tab().as_deref(), Some("rev"));
        candidate.typed(':');
        candidate.backspace();
        candidate.typed('r');
        assert_eq!(candidate.tab(), None);
    }

    #[test]
    fn unique_partial_completes_then_exact_replaces() {
        use super::{Candidate, Decision, decide};

        let mut candidate = Candidate::default();
        for c in "请用:rev".chars() {
            candidate.typed(c);
        }
        let name = candidate.tab().unwrap();
        let decision = decide(&name, ["review"]);
        assert_eq!(decision, Decision::Complete("iew".into()));
        candidate.resume(name, "iew");
        assert_eq!(
            decide(&candidate.tab().unwrap(), ["review"]),
            Decision::Replace
        );
    }
}
