//! What an add-on may read from the internet: websites the user approved by name, and nothing on this machine or in the
//! home network.

use futures_util::future::BoxFuture;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{redirect, Url};
use serde_json::Value;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

const MAX_URL: usize = 2000;
const MAX_ANSWER: usize = 256 * 1024;
const MAX_REDIRECTS: usize = 5;
const TIME: Duration = Duration::from_secs(10);

/// The add-on did not get this website approved, or the address is not one that may be asked.
pub const NOT_ALLOWED: &str = "not allowed";
const REDIRECT: &str = "redirect not allowed";
const TIMED_OUT: &str = "timed out";
const TOO_BIG: &str = "answer too big";
const FAILED: &str = "request failed";

/// An exact public name as `hosts` in `module.json` may list it. Whether it leads to a public address is looked up
/// again at every request.
pub fn host_ok(name: &str) -> bool {
    const NOT_PUBLIC: [&str; 9] = ["local", "localhost", "internal", "lan", "home", "arpa", "onion", "test", "ts.net"];
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    // A last part that starts with a digit makes the whole an address in some spelling, such as `1.2.3.0x7f`.
    let last = name.rsplit('.').next().unwrap_or_default();
    name.len() <= 253
        && name.contains('.')
        && name.split('.').all(label)
        && !last.starts_with(|c: char| c.is_ascii_digit())
        && !NOT_PUBLIC.iter().any(|end| name.strip_suffix(end).is_some_and(|rest| rest.ends_with('.')))
}

/// Not this machine, not the home network, not Tailscale, and nothing that stands for one of those.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !matches!(
        (a, b, c),
        (0 | 10 | 127 | 224.., ..) | (100, 64..=127, _) | (169, 254, _) | (172, 16..=31, _) | (192, 168, _) | (198, 18 | 19, _)
            | (192, 0, 0 | 2) | (192, 88, 99) | (198, 51, 100) | (203, 0, 113)
    )
}

fn public_v6(ip: Ipv6Addr) -> bool {
    match ip.segments() {
        // IPv4 through an IPv6-only network
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => {
            let ([a, b], [c, d]) = (hi.to_be_bytes(), lo.to_be_bytes());
            public_v4(Ipv4Addr::new(a, b, c, d))
        }
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// Whether a public address belongs to this machine or, with IPv6, to a device next to it. Asks the system which
/// address of ours would be used; nothing is sent.
fn nearby(ip: IpAddr) -> bool {
    let any: SocketAddr = if ip.is_ipv6() { (Ipv6Addr::UNSPECIFIED, 0).into() } else { (Ipv4Addr::UNSPECIFIED, 0).into() };
    let ours = std::net::UdpSocket::bind(any).and_then(|s| s.connect((ip, 443)).and_then(|()| s.local_addr()));
    match (ip, ours.map(|a| a.ip())) {
        (IpAddr::V6(a), Ok(IpAddr::V6(b))) => a.segments()[..4] == b.segments()[..4],
        (a, Ok(b)) => a == b,
        (_, Err(_)) => false, // no way there at all
    }
}

type Lookup = Arc<dyn Fn(String) -> BoxFuture<'static, std::io::Result<Vec<SocketAddr>>> + Send + Sync>;

/// How names are found and reached. The tests put a server of their own in the place of the internet.
struct Net {
    scheme: &'static str,
    lookup: Lookup,
    refused: fn(IpAddr) -> bool,
}

impl Net {
    fn internet() -> Net {
        let lookup: Lookup = Arc::new(|name| Box::pin(async move { Ok(tokio::net::lookup_host((name, 0)).await?.collect()) }));
        Net { scheme: "https", lookup, refused: |ip| !is_public(ip) || nearby(ip) }
    }
}

/// Finds only addresses that may be asked, so the connection goes to one that was checked, also after a redirect.
struct Checked {
    lookup: Lookup,
    refused: fn(IpAddr) -> bool,
}

impl Resolve for Checked {
    fn resolve(&self, name: Name) -> Resolving {
        let (found, refused) = ((self.lookup)(name.as_str().to_string()), self.refused);
        Box::pin(async move {
            let found = found.await?;
            if found.iter().any(|a| refused(a.ip())) {
                return Err("leads to a private address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// `url`, when it is one that an add-on with these approved names may ask.
fn allowed(url: &str, hosts: &[String], scheme: &str) -> Option<Url> {
    // the parser would drop these silently
    if url.len() > MAX_URL || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let url = Url::parse(url).ok()?;
    may_ask(&url, hosts, scheme).then_some(url)
}

fn may_ask(url: &Url, hosts: &[String], scheme: &str) -> bool {
    url.scheme() == scheme
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| host_ok(h) && hosts.iter().any(|a| a == h))
}

#[derive(Debug, PartialEq)]
pub enum Body {
    Json(Value),
    Text(String),
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Body,
}

/// Reads `url` for an add-on whose approved websites are `hosts`.
pub async fn fetch(url: &str, hosts: &[String]) -> Result<Answer, &'static str> {
    ask(url, hosts, &Net::internet()).await
}

async fn ask(url: &str, hosts: &[String], net: &Net) -> Result<Answer, &'static str> {
    let url = allowed(url, hosts, net.scheme).ok_or(NOT_ALLOWED)?;
    let (names, scheme) = (hosts.to_vec(), net.scheme);
    let follow = redirect::Policy::custom(move |next| {
        if next.previous().len() <= MAX_REDIRECTS && may_ask(next.url(), &names, scheme) {
            next.follow()
        } else {
            next.error(REDIRECT)
        }
    });
    // A client for each request: nothing is carried over from one add-on to another. No proxy: it would look up the name itself.
    let client = reqwest::Client::builder()
        .dns_resolver(Arc::new(Checked { lookup: net.lookup.clone(), refused: net.refused }))
        .redirect(follow)
        .referer(false)
        .no_proxy()
        .user_agent("hud-app")
        .timeout(TIME)
        .build()
        .map_err(|_| FAILED)?;
    let why = |e: reqwest::Error| match () {
        () if e.is_redirect() => REDIRECT,
        () if e.is_timeout() => TIMED_OUT,
        () => FAILED,
    };
    let mut resp = client.get(url).send().await.map_err(why)?;
    let status = resp.status().as_u16();
    if resp.content_length().is_some_and(|n| n > MAX_ANSWER as u64) {
        return Err(TOO_BIG);
    }
    let mut bytes = Vec::new();
    while let Some(part) = resp.chunk().await.map_err(why)? {
        if bytes.len() + part.len() > MAX_ANSWER {
            return Err(TOO_BIG);
        }
        bytes.extend_from_slice(&part);
    }
    let body = serde_json::from_slice(&bytes).map_or_else(|_| Body::Text(String::from_utf8_lossy(&bytes).into_owned()), Body::Json);
    Ok(Answer { status, body })
}

/// How often each tile may ask: ten times at once, then once every five seconds.
#[derive(Default)]
pub struct Turns(HashMap<String, (f64, f64)>); // what a tile has left, and since when

impl Turns {
    const MOST: f64 = 10.0;
    const SECS: f64 = 5.0;

    pub fn take(&mut self, tile: &str, now: f64) -> bool {
        let left = |&(left, at): &(f64, f64)| (left + (now - at).max(0.0) / Self::SECS).min(Self::MOST);
        self.0.retain(|_, had| left(had) < Self::MOST); // the others are as good as new
        let left = self.0.get(tile).map_or(Self::MOST, left);
        if left < 1.0 {
            return false;
        }
        self.0.insert(tile.to_string(), (left - 1.0, now));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::site;
    use super::*;

    fn ok(body: &str) -> Vec<u8> {
        format!("HTTP/1.1 200 OK\r\nSet-Cookie: a=b\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    }

    /// Every name leads to `at`; `refused` is what is asked of each address.
    fn to(at: SocketAddr, refused: fn(IpAddr) -> bool) -> Net {
        Net { scheme: "http", lookup: Arc::new(move |_| Box::pin(async move { Ok(vec![at]) })), refused }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_https_on_the_usual_port_to_an_approved_name() {
        let hosts = names(&["api.example.com"]);
        let good = |u: &str| allowed(u, &hosts, "https").is_some();
        for ok in ["https://api.example.com", "https://api.example.com/v1?q=a%20b#x", "https://api.example.com:443/", "https://API.example.com/"] {
            assert!(good(ok), "{ok}");
        }
        for bad in [
            "", "http://api.example.com/", "https://example.com/", "https://x.api.example.com/", "https://api.example.com.evil.com/", "https://api.example.com./",
            "https://api.example.com:8443/", "https://api.example.com@evil.com/", "https://evil.com@api.example.com/", "https://a:b@api.example.com/",
            "https://evil.com\\@api.example.com/", "https://127.0.0.1/", "https://[::1]/", "https://2130706433/", "file:///etc/passwd", "ftp://api.example.com/",
            "//api.example.com/", "api.example.com", "https://api.example.com/\n", " https://api.example.com/", "https://api.exam\tple.com/", "javascript:alert(1)",
        ] {
            assert!(!good(bad), "{bad}");
        }
        assert!(!good(&format!("https://api.example.com/{}", "a".repeat(MAX_URL))));
    }

    #[test]
    fn private_addresses_are_not_public() {
        for ip in [
            "0.0.0.0", "10.1.2.3", "100.64.0.1", "100.127.255.255", "127.0.0.1", "127.9.9.9", "169.254.169.254", "172.16.0.1", "172.31.255.255", "192.0.0.8",
            "192.0.2.1", "192.88.99.1", "192.168.1.1", "198.18.0.1", "198.19.255.255", "198.51.100.7", "203.0.113.7", "224.0.0.251", "239.1.1.1", "240.0.0.1",
            "255.255.255.255", "::", "::1", "::ffff:127.0.0.1", "::ffff:8.8.8.8", "::7f00:1", "64:ff9b::7f00:1", "64:ff9b::c0a8:101", "64:ff9b:1::1", "100::1",
            "fc00::1", "fd7a:115c:a1e0::1", "fe80::1", "fec0::1", "ff02::fb", "2001::1", "2001:10::1", "2001:db8::1", "2002:7f00:1::", "3fff::1", "4000::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.63.255.255", "100.128.0.1", "172.15.0.1", "172.32.0.1", "192.167.1.1", "223.255.255.255", "2606:4700::1111", "2a00:1450::1", "64:ff9b::808:808"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn this_machine_is_near_itself() {
        assert!(nearby("127.0.0.1".parse().unwrap()));
    }

    /// The other tests put a net of their own in its place.
    #[test]
    fn the_internet_is_https_and_nothing_at_home() {
        let net = Net::internet();
        assert_eq!(net.scheme, "https");
        for ip in ["127.0.0.1", "192.168.1.1", "100.64.0.1", "10.0.0.1", "169.254.1.1", "::1", "fd00::1"] {
            assert!((net.refused)(ip.parse().unwrap()), "{ip}");
        }
        assert!(!(net.refused)("8.8.8.8".parse().unwrap()), "add-ons reach nothing");
    }

    #[tokio::test]
    async fn a_name_that_points_here_is_not_connected_to() {
        let (at, seen) = site(|_| ok("{}")).await;
        let hosts = names(&["a.example.com"]);
        assert_eq!(ask("http://a.example.com/", &hosts, &to(at, |ip| !is_public(ip))).await.unwrap_err(), FAILED);
        // one good address does not make up for a bad one
        let both = Net { scheme: "http", lookup: Arc::new(move |_| Box::pin(async move { Ok(vec![at, "10.0.0.1:80".parse().unwrap()]) })), refused: |ip| ip.to_string() == "10.0.0.1" };
        assert_eq!(ask("http://a.example.com/", &hosts, &both).await.unwrap_err(), FAILED);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(ask("http://a.example.com/", &hosts, &to(at, |_| false)).await.unwrap().status, 200);
    }

    #[tokio::test]
    async fn a_redirect_goes_only_to_an_approved_name() {
        fn answer(path: &str) -> Vec<u8> {
            let to = |u: &str| format!("HTTP/1.1 302 Found\r\nLocation: {u}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            match path {
                "/other" => to("http://b.example.com/end"),
                "/evil" => to("http://evil.example.com/end"),
                "/local" => to("http://127.0.0.1/end"),
                "/port" => to("http://b.example.com:47821/end"),
                "/round" => to("/round"),
                _ => ok("\"end\""),
            }
        }
        let (at, seen) = site(answer).await;
        let hosts = names(&["a.example.com", "b.example.com"]);
        let net = to(at, |_| false);
        assert_eq!(ask("http://a.example.com/other", &hosts, &net).await.unwrap().body, Body::Json(serde_json::json!("end")));
        for path in ["evil", "local", "port", "round"] {
            assert_eq!(ask(&format!("http://a.example.com/{path}"), &hosts, &net).await.unwrap_err(), REDIRECT, "{path}");
        }
        let ends = seen.lock().unwrap().iter().filter(|r| r.starts_with("GET /end")).count();
        assert_eq!(ends, 1);
    }

    #[tokio::test]
    async fn more_than_256_kb_is_an_error() {
        let (at, _) = site(|path| match path {
            "/said" => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", MAX_ANSWER + 1).into_bytes(),
            "/unsaid" => format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{}", "a".repeat(MAX_ANSWER + 1)).into_bytes(),
            _ => ok(&"a".repeat(MAX_ANSWER)),
        })
        .await;
        let (hosts, net) = (names(&["a.example.com"]), to(at, |_| false));
        assert_eq!(ask("http://a.example.com/said", &hosts, &net).await.unwrap_err(), TOO_BIG);
        assert_eq!(ask("http://a.example.com/unsaid", &hosts, &net).await.unwrap_err(), TOO_BIG);
        assert_eq!(ask("http://a.example.com/", &hosts, &net).await.unwrap().body, Body::Text("a".repeat(MAX_ANSWER)));
    }

    #[tokio::test]
    async fn it_says_nothing_about_the_user() {
        let (at, seen) = site(|path| if path == "/a" { b"HTTP/1.1 302 Found\r\nLocation: /b\r\nSet-Cookie: a=b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec() } else { ok("x") }).await;
        ask("http://a.example.com/a", &names(&["a.example.com"]), &to(at, |_| false)).await.unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for (asked, path) in seen.iter().zip(["/a", "/b"]) {
            let mut lines: Vec<String> = asked.trim_end().lines().map(str::to_lowercase).collect();
            lines.sort();
            assert_eq!(lines, ["accept: */*".to_string(), format!("get {path} http/1.1"), "host: a.example.com".into(), "user-agent: hud-app".into()]);
        }
    }

    #[test]
    fn ten_at_once_then_one_every_five_seconds() {
        let mut turns = Turns::default();
        assert!((0..10).all(|_| turns.take("a", 100.0)));
        assert!(!turns.take("a", 104.0));
        assert!(turns.take("b", 104.0), "each tile has its own");
        assert!(turns.take("a", 105.5));
        assert!(!turns.take("a", 105.5));
        assert!((0..10).all(|_| turns.take("a", 1000.0)));
        assert!(!turns.take("a", 1000.0));
        assert!(!turns.take("a", 1.0), "a clock that goes back gives nothing");
    }
}
