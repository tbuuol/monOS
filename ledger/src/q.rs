//! Die Werte einer Anfrage (?name=wert&...), entschluesselt; bei doppelten Namen gilt der erste

pub struct Q(Vec<(String, String)>);

pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match b[i] {
            b'%' => match (b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Q {
    pub fn of(query: &str) -> Q {
        Q(query.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (decode(k), decode(v))).collect())
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }

    /// Wie `get`, aber ein leerer Wert ist keiner
    pub fn given(&self, k: &str) -> Option<&str> {
        self.get(k).filter(|v| !v.is_empty())
    }

    pub fn num(&self, k: &str, d: u64) -> u64 {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_apart_and_the_first_counts() {
        let q = Q::of("net=test&owner=%40a%2Bb&limit=7&net=kot&x&bad=%4");
        assert_eq!((q.get("net"), q.get("owner"), q.num("limit", 1), q.num("offset", 3)), (Some("test"), Some("@a+b"), 7, 3));
        assert_eq!((q.get("x"), q.given("x"), q.get("bad"), q.get("no")), (Some(""), None, Some("%4"), None));
    }
}
