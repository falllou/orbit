//! The part of HTTP/1.1 a browser needs, read strictly: anything unusual is refused.

/// Of the request line and the headers together.
pub const MAX_HEAD: usize = 16 << 10;
const MAX_HEADERS: usize = 64;

#[derive(Debug, PartialEq)]
pub struct Request {
    pub post: bool,
    /// Without the query, not decoded.
    pub path: String,
    pub query: String,
    /// Names in lowercase.
    headers: Vec<(String, String)>,
    pub length: u64,
}

impl Request {
    /// `None` when missing, or sent twice: two values could be read two ways.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(n, _)| n == name);
        let first = found.next()?;
        found.next().is_none().then_some(&first.1)
    }

    pub fn has(&self, name: &str) -> bool {
        self.headers.iter().any(|(n, _)| n == name)
    }

    /// The value of a cookie, whatever else the browser sends with it.
    pub fn cookie(&self, name: &str) -> Option<&str> {
        let all = self.header("cookie")?;
        all.split("; ")
            .find_map(|c| c.strip_prefix(name)?.strip_prefix('='))
    }

    /// A value of the query, decoded.
    pub fn query(&self, name: &str) -> Option<String> {
        self.query
            .split('&')
            .find_map(|p| decode(p.strip_prefix(name)?.strip_prefix('=')?))
    }
}

/// Where the headers end, the empty line included.
pub fn head_end(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
}

/// Reads a head that ends with its empty line. The error is the status to answer.
pub fn parse_head(head: &[u8]) -> Result<Request, u16> {
    let text = std::str::from_utf8(head).map_err(|_| 400u16)?;
    let text = text.strip_suffix("\r\n\r\n").ok_or(400u16)?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (first.next(), first.next(), first.next(), first.next())
    else {
        return Err(400);
    };
    if version != "HTTP/1.1" {
        return Err(505);
    }
    let post = match method {
        "GET" => false,
        "POST" => true,
        _ => return Err(405),
    };
    // Also refuses the absolute form "http://host/path", which would hide another host.
    if !target.starts_with('/') || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(400);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        post,
        path: path.into(),
        query: query.into(),
        headers: Vec::new(),
        length: 0,
    };
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        let token = |b: u8| b.is_ascii_alphanumeric() || b"-_.!#$%&'*+^`|~".contains(&b);
        let value = value.trim_matches([' ', '\t']);
        if name.is_empty() || !name.bytes().all(token) || value.contains(|c| c < ' ' && c != '\t') {
            return Err(400);
        }
        if request.headers.len() == MAX_HEADERS {
            return Err(431);
        }
        request
            .headers
            .push((name.to_ascii_lowercase(), value.into()));
    }
    if request.has("transfer-encoding") {
        return Err(411);
    }
    if request.has("content-length") {
        let length = request.header("content-length").ok_or(400u16)?;
        if !length.bytes().all(|b| b.is_ascii_digit()) {
            return Err(400);
        }
        request.length = length.parse().map_err(|_| 413u16)?;
        // An empty text parses as an error above; a GET has no use for a body.
        if !post && request.length > 0 {
            return Err(400);
        }
    } else if post {
        return Err(411);
    }
    Ok(request)
}

/// Undoes percent-encoding. `None` when malformed, or not UTF-8.
fn decode(value: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = value.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let digit = |b: Option<u8>| (b? as char).to_digit(16);
                (digit(bytes.next())? << 4 | digit(bytes.next())?) as u8
            }
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Request, u16> {
        parse_head(s.as_bytes())
    }

    #[test]
    fn a_browser_request_is_read() {
        let r = parse(
            "POST /api/x?since=3&name=a%20%C3%A9 HTTP/1.1\r\nHost: h:1\r\nCookie: a=1; orbit=zz\r\nContent-Length: 12\r\n\r\n",
        )
        .unwrap();
        assert!(r.post && r.path == "/api/x" && r.length == 12);
        assert_eq!(r.query("name").as_deref(), Some("a é"));
        assert_eq!(r.query("nam"), None);
        assert_eq!(r.header("host"), Some("h:1"));
        assert_eq!(r.cookie("orbit"), Some("zz"));
        assert_eq!(r.cookie("ilo"), None);
    }

    #[test]
    fn unusual_requests_are_refused() {
        for (text, status) in [
            ("\r\n\r\n", 400),
            ("GET  / HTTP/1.1\r\n\r\n", 400),
            ("GET http://evil/ HTTP/1.1\r\n\r\n", 400),
            ("GET / HTTP/1.0\r\n\r\n", 505),
            ("PUT / HTTP/1.1\r\n\r\n", 405),
            ("GET / HTTP/1.1\r\nHost : a\r\n\r\n", 400),
            ("GET / HTTP/1.1\r\nA: b\r\n folded\r\n\r\n", 400),
            ("GET / HTTP/1.1\r\nA: b\nHost: c\r\n\r\n", 400),
            ("POST / HTTP/1.1\r\n\r\n", 411),
            ("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n", 411),
            ("POST / HTTP/1.1\r\nContent-Length: +1\r\n\r\n", 400),
            ("POST / HTTP/1.1\r\nContent-Length: \r\n\r\n", 413),
            (
                "POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
                400,
            ),
            (
                "POST / HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\n",
                413,
            ),
            ("GET / HTTP/1.1\r\nContent-Length: 5\r\n\r\n", 400),
        ] {
            assert_eq!(parse(text), Err(status), "{text:?}");
        }
        let many = "A: b\r\n".repeat(MAX_HEADERS + 1);
        assert_eq!(parse(&format!("GET / HTTP/1.1\r\n{many}\r\n")), Err(431));
        assert_eq!(parse_head(b"GET /\xff HTTP/1.1\r\n\r\n"), Err(400));
        let two = parse("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n").unwrap();
        assert_eq!(two.header("host"), None);
    }

    #[test]
    fn broken_percent_codes_give_nothing() {
        for s in ["%", "%4", "%zz", "%ff", "%+1"] {
            assert_eq!(decode(s), None, "{s}");
        }
    }
}
