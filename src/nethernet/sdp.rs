//! SDP: the text in which a client says how it wants to be connected, and ours in return.
use std::fmt::Write;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub user: String,
    /// SHA-256 of the certificate the client will show.
    pub fingerprint: [u8; 32],
    mid: String,
    /// The biggest message it takes.
    pub max_message: usize,
    /// The client's own addresses in its network.
    pub addresses: Vec<IpAddr>,
}
impl Offer {
    pub fn read(text: &str) -> Result<Self, String> {
        let value = |name: &str| text.lines().find_map(|l| l.strip_prefix("a=")?.strip_prefix(name)).map(str::trim);
        if !text.lines().any(|l| l.starts_with("m=application ") && l.contains("SCTP")) {
            return Err("the offer has no data channels".into());
        }
        if value("setup:") == Some("passive") {
            return Err("the client wants the server to begin the encryption, which it can't".into());
        }
        let plain = |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic());
        let user = value("ice-ufrag:").filter(|u| plain(u, 256)).ok_or("the offer has no ICE name")?;
        let mid = value("mid:").unwrap_or("0");
        if !plain(mid, 32) {
            return Err("the offer has a strange mid".into());
        }
        let hash = text.lines().filter_map(|l| l.strip_prefix("a=fingerprint:")?.trim().split_once(' '));
        let hash = hash.filter(|(kind, _)| kind.eq_ignore_ascii_case("sha-256")).find_map(|(_, h)| fingerprint(h));
        let max = value("max-message-size:").and_then(|v| v.parse().ok()).unwrap_or(65536);
        let fingerprint = hash.ok_or("the offer has no SHA-256 fingerprint")?;
        // a=candidate:1 1 udp 2130706431 192.168.0.5 50000 typ host
        let addresses = text.lines().filter_map(|l| l.strip_prefix("a=candidate:")).filter(|l| l.contains(" typ host"));
        let mut addresses: Vec<IpAddr> = addresses.filter_map(|l| l.split(' ').nth(4)?.parse().ok()).take(32).collect();
        addresses.sort_by_key(IpAddr::is_ipv6); // servers rarely listen there
        addresses.truncate(8);
        Ok(Self { user: user.into(), fingerprint, mid: mid.into(), max_message: if max == 0 { usize::MAX } else { max }, addresses })
    }
}
fn fingerprint(text: &str) -> Option<[u8; 32]> {
    let v: Option<Vec<u8>> = text.split(':').map(|b| u8::from_str_radix(b, 16).ok()).collect();
    v?.try_into().ok()
}
/// What we answer.
pub struct Answer<'a> {
    pub user: &'a str,
    pub password: &'a str,
    pub fingerprint: [u8; 32],
    /// Where the client can reach us, the best first: an IP address or a name, and the UDP port.
    pub addresses: &'a [(String, u16)],
}
impl Answer<'_> {
    /// `sign` gets the text and makes the identity for it.
    pub fn write(&self, offer: &Offer, sign: impl FnOnce(&str) -> String) -> String {
        let hash = self.fingerprint.map(|b| format!("{b:02X}")).join(":");
        let mut s = format!(
            "v=0\r\no=- {} 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE {}\r\na=ice-lite\r\na=msid-semantic: WMS\r\na=fingerprint:sha-256 {hash}\r\n",
            u32::from_le_bytes(crate::host::random()),
            offer.mid
        );
        let identity = sign(&s);
        let _ = write!(
            s,
            "a=identity:{identity}\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:{}\r\na=ice-pwd:{}\r\n\
             a=setup:passive\r\na=mid:{}\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n",
            self.user, self.password, offer.mid
        );
        for (i, (address, port)) in self.addresses.iter().enumerate() {
            let priority = 2_130_706_431 - i as u32 * 256;
            let _ = write!(s, "a=candidate:{} 1 udp {priority} {address} {port} typ host\r\n", i + 1);
        }
        s + "a=end-of-candidates\r\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_offer() {
        let hash = ["AB"; 32].join(":");
        let text = format!(
            "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=ice-ufrag:abcd\r\n\
             a=fingerprint:sha-256 {hash}\r\na=setup:actpass\r\na=mid:data\r\na=max-message-size:262144\r\n\
             a=candidate:1 1 udp 2130706431 192.168.0.5 50000 typ host\r\na=candidate:2 1 udp 1 x.local 50000 typ host\r\na=candidate:3\r\n"
        );
        let o = Offer::read(&text).unwrap();
        assert_eq!(
            o,
            Offer {
                user: "abcd".into(),
                fingerprint: [0xab; 32],
                mid: "data".into(),
                max_message: 262_144,
                addresses: vec![[192, 168, 0, 5].into()]
            }
        );
        assert!(Offer::read(&text.replace(":AB", "")).is_err() && Offer::read(&text.replace("actpass", "passive")).is_err());
        assert!(Offer::read("").is_err() && Offer::read(&text.replace("ice-ufrag:abcd", "x")).is_err());
        let a = Answer { user: "u", password: "p", fingerprint: [1; 32], addresses: &[("10.0.0.1".into(), 19132)] };
        let t = a.write(&o, |s| if s.contains("a=fingerprint") { "ID".into() } else { String::new() });
        let at = |x: &str| t.find(x).unwrap_or_else(|| panic!("{x} is missing"));
        assert!(at("a=fingerprint") < at("a=identity:ID") && at("a=identity") < at("m=application") && t.contains("a=mid:data\r\n"));
        assert!(t.contains("a=candidate:1 1 udp 2130706431 10.0.0.1 19132 typ host\r\n"));
    }
}
