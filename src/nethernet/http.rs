//! The little bit of HTTP that clients need to ask for the server's status and to send their offer.

const MAX_HEAD: usize = 16 << 10;
const MAX_BODY: usize = 128 << 10;

#[derive(Debug, PartialEq)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// The address the player typed in.
    pub host: String,
    pub body: String,
    pub keep: bool,
}
/// Collects the bytes of one connection.
#[derive(Default)]
pub struct Http {
    buffer: Vec<u8>,
    asked_to_continue: bool,
}
#[derive(Debug, PartialEq)]
pub enum Next {
    Request(Request),
    /// More bytes have to come. With `true`, the client waits for a go-ahead.
    Wait(bool),
    /// Hang up, because of this.
    Bad(&'static str),
}
impl Http {
    pub fn add(&mut self, data: &[u8]) {
        self.buffer.extend_from_slice(data);
    }
    pub fn next(&mut self) -> Next {
        // The client tries HTTPS first. Hanging up at once makes it try HTTP.
        if self.buffer.first() == Some(&0x16) {
            return Next::Bad("it tried HTTPS first, which is normal");
        }
        let Some(end) = self.buffer.windows(4).position(|w| w == b"\r\n\r\n") else {
            return if self.buffer.len() > MAX_HEAD { Next::Bad("the HTTP header is too long") } else { Next::Wait(false) };
        };
        if end > MAX_HEAD {
            return Next::Bad("the HTTP header is too long");
        }
        let head = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(path), Some(version)) = (first.next(), first.next(), first.next()) else {
            return Next::Bad("not HTTP");
        };
        if !version.starts_with("HTTP/1.") {
            return Next::Bad("not HTTP");
        }
        let headers: Vec<(String, &str)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_ascii_lowercase(), v.trim())).collect();
        let header = |name: &str| headers.iter().find(|h| h.0 == name).map(|h| h.1);
        if header("transfer-encoding").is_some() {
            return Next::Bad("chunked HTTP requests aren't supported");
        }
        let Ok(size) = header("content-length").unwrap_or("0").parse::<usize>() else { return Next::Bad("the length isn't a number") };
        if size > MAX_BODY {
            return Next::Bad("the HTTP request is too long");
        }
        if self.buffer.len() < end + 4 + size {
            let ask = header("expect").is_some() && !self.asked_to_continue;
            self.asked_to_continue |= ask;
            return Next::Wait(ask);
        }
        self.asked_to_continue = false;
        let body = String::from_utf8_lossy(&self.buffer[end + 4..end + 4 + size]).into_owned();
        self.buffer.drain(..end + 4 + size);
        let close = header("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
        let host = header("host").unwrap_or_default().into();
        Next::Request(Request { method: method.into(), path: path.into(), host, body, keep: !close && version == "HTTP/1.1" })
    }
}
pub fn answer(status: u16, kind: &str, body: &str, keep: bool) -> Vec<u8> {
    let word = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        _ => "Service Unavailable",
    };
    let connection = if keep { "keep-alive" } else { "close" };
    format!(
        "HTTP/1.1 {status} {word}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: {connection}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}
/// Splits `example.com:19132`, `1.2.3.4` and `[::1]:19132`.
pub fn host_and_port(host: &str) -> Option<(String, Option<u16>)> {
    let (name, port) = if let Some(v6) = host.strip_prefix('[') {
        let (name, rest) = v6.split_once(']')?;
        name.parse::<std::net::Ipv6Addr>().ok()?;
        (name, rest.strip_prefix(':'))
    } else {
        host.split_once(':').map_or((host, None), |(n, p)| (n, Some(p)))
    };
    let good = !name.is_empty() && name.len() < 254 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
    let port = port.map(str::parse).transpose().ok()?;
    good.then(|| (name.to_owned(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_in_pieces() {
        let mut h = Http::default();
        let text = b"POST /v1/join/77 HTTP/1.1\r\nHost: a.example:19132\r\nContent-Length: 5\r\n\r\nv=0\r\nGET /v1/join HTTP/1.1\r\n\r\n";
        for b in &text[..text.len() - 25] {
            h.add(&[*b]);
            if h.buffer.len() < text.len() - 25 {
                assert_eq!(h.next(), Next::Wait(false));
            }
        }
        let r = Request { method: "POST".into(), path: "/v1/join/77".into(), host: "a.example:19132".into(), body: "v=0\r\n".into(), keep: true };
        assert_eq!(h.next(), Next::Request(r));
        h.add(b"GET /v1/join HTTP/1.1\r\n\r\n");
        assert!(matches!(h.next(), Next::Request(r) if r.method == "GET" && r.body.is_empty()));
        assert_eq!(h.next(), Next::Wait(false));
    }
    #[test]
    fn nonsense() {
        let next = |b: &[u8]| {
            let mut h = Http::default();
            h.add(b);
            h.next()
        };
        assert!(matches!(next(&[0x16, 3, 1]), Next::Bad(_)) && matches!(next(&[b'a'; 20000]), Next::Bad(_)));
        assert!(matches!(next(b"POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n"), Next::Bad(_)));
        assert!(matches!(next(b"POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n"), Next::Bad(_)) && matches!(next(b"\r\n\r\n"), Next::Bad(_)));
        assert_eq!(next(b"POST / HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 5\r\n\r\n"), Next::Wait(true));
        assert_eq!(host_and_port("1.2.3.4:5"), Some(("1.2.3.4".into(), Some(5))));
        assert_eq!(host_and_port("[::1]"), Some(("::1".into(), None)));
        assert_eq!((host_and_port("a b"), host_and_port("a:x"), host_and_port("a\r\nb")), (None, None, None));
    }
}
