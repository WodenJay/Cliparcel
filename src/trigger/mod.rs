#[derive(Default)]
pub(crate) struct Candidate(Option<String>);

impl Candidate {
    pub(crate) fn typed(&mut self, c: char) {
        match c {
            ':' => self.0 = Some(String::new()),
            'a'..='z' | '0'..='9' | '-' => match &mut self.0 {
                Some(name) if name.len() < 64 => name.push(c),
                _ => self.clear(),
            },
            _ => self.clear(),
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }

    pub(crate) fn tab(&mut self) -> Option<String> {
        self.0.take().filter(|name| !name.is_empty())
    }
}
