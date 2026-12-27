//! The two Kotak sockets: live prices (binary) and order/position news (text).
use crate::model::Quote;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io::ErrorKind,
    net::TcpStream,
    time::{Duration, Instant},
};
use tungstenite::{Error, Message, WebSocket, connect, stream::MaybeTlsStream};

#[derive(Debug, PartialEq)]
pub enum Tick {
    Index {
        name: String,
        value: f64,
        close: f64,
    },
    /// Last price only: the other numbers of the quote stay as they were.
    Light {
        key: String,
        ltp: f64,
    },
    Full {
        key: String,
        ltp: f64,
        bid: f64,
        ask: f64,
        oi: f64,
    },
}
const EXCHANGES: [&str; 11] =
    ["none", "nse_cm", "nse_fo", "cde_fo", "nse_com", "bse_cm", "bse_fo", "bse_cd", "bse_co", "mcx_fo", "ncd_co"];

pub type Dividers = HashMap<u8, f64>;

pub fn dividers(login: &Value) -> Dividers {
    let mut d = Dividers::new();
    for (name, v) in login["exchanges"].as_object().into_iter().flatten() {
        let id = v["value"].as_u64().map(|v| v as u8);
        let id = id.or_else(|| EXCHANGES.iter().position(|e| e == name).map(|i| i as u8));
        if let (Some(id), Some(by)) = (id, v["divider"].as_f64().filter(|b| *b > 0.)) {
            d.insert(id, by);
        }
    }
    d
}

/// One frame holds several packets; each begins with its own length.
pub fn decode(mut f: &[u8], div: &Dividers) -> Vec<Tick> {
    let mut out = Vec::new();
    while f.len() >= 9 {
        let n = u16::from_le_bytes([f[0], f[1]]) as usize;
        if n < 9 || n > f.len() {
            break;
        }
        out.extend(packet(&f[..n], div));
        f = &f[n..];
    }
    out
}
fn packet(p: &[u8], div: &Dividers) -> Option<Tick> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(p.get(i..i + 4)?.try_into().ok()?));
    let (code, exchange, level) = (u16::from_le_bytes([p[2], p[3]]), p[4], p[5]);
    let by = div.get(&exchange).copied().unwrap_or(100.);
    let price = |i: usize| u32_at(i).map(|v| f64::from(v as i32) / by);
    if code == 7207 {
        let name = p.get(66..87)?.split(|b| *b == 0).next()?;
        return Some(Tick::Index {
            name: String::from_utf8_lossy(name).trim().to_string(),
            value: price(29)?,
            close: price(17)?,
        });
    }
    if matches!(code, 104 | 105 | 6511 | 6521) {
        return None;
    }
    let key = format!("{}|{}", EXCHANGES.get(exchange as usize)?, u32_at(9)?);
    match level {
        1 => Some(Tick::Light { key, ltp: price(21)? }),
        2 | 4 | 8 | 16 => {
            // Rows of 16 bytes: quantity, price, orders. First all bids, then all asks.
            let bids = if level == 4 { 1 } else { u32_at(89)? as usize };
            let row = |i: usize| price(144 + i.min(1000) * 16 + 8).unwrap_or(0.);
            Some(Tick::Full {
                key,
                ltp: price(69)?,
                bid: if bids > 0 { row(0) } else { 0. },
                ask: row(bids),
                oi: f64::from(u32_at(103)?),
            })
        }
        _ => None,
    }
}
pub fn apply(q: &mut HashMap<String, Quote>, t: Tick) {
    match t {
        Tick::Light { key, ltp } => q.entry(key).or_default().ltp = ltp,
        Tick::Full { key, ltp, bid, ask, oi } => {
            q.insert(key, Quote { ltp, bid, ask, oi });
        }
        Tick::Index { .. } => {}
    }
}

pub enum End {
    /// Asked to stop.
    Stopped,
    /// Kotak refused the session.
    Refused,
    Lost(String),
}

/// A socket that never waits long, so it can also send, ping and stop.
pub struct Socket {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    heard: Instant,
    pinged: Instant,
}
impl Socket {
    pub fn open(url: &str) -> Result<Self, String> {
        let (ws, _) = connect(url).map_err(|e| e.to_string())?;
        let tcp = match ws.get_ref() {
            MaybeTlsStream::Plain(s) => s,
            MaybeTlsStream::Rustls(s) => &s.sock,
            _ => return Err("unknown kind of connection".into()),
        };
        tcp.set_read_timeout(Some(Duration::from_millis(50))).map_err(|e| e.to_string())?;
        tcp.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
        tcp.set_nodelay(true).ok();
        Ok(Self { ws, heard: Instant::now(), pinged: Instant::now() })
    }
    pub fn send(&mut self, text: String) -> Result<(), String> {
        self.ws.send(Message::text(text)).map_err(|e| e.to_string())
    }
    /// The next message, or None when nothing came for a moment.
    pub fn read(&mut self) -> Result<Option<Message>, String> {
        if self.pinged.elapsed() > Duration::from_secs(20) {
            self.pinged = Instant::now();
            self.ws.send(Message::Ping(Vec::new().into())).map_err(|e| e.to_string())?;
        }
        match self.ws.read() {
            Ok(Message::Close(_)) => Err("closed by Kotak".into()),
            Ok(m) => {
                self.heard = Instant::now();
                Ok(Some(m))
            }
            Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if self.heard.elapsed() > Duration::from_secs(60) {
                    return Err("no answer for a minute".into());
                }
                Ok(None)
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// First message on the price socket. `sid` is the session id, `token` the session token.
pub fn hello(ucc: &str, sid: &str, token: &str) -> String {
    json!({
        "user": ucc, "auth": sid, "token": token, "format": "native_batch", "source": "NEOTRADEAPI",
        "platform": "NEOTRADEAPI", "sdk_version": 1.1, "sdk_date": "2026-12-21",
    })
    .to_string()
}
/// First message on the order socket: plain text, not JSON.
pub fn hello_orders(sid: &str, token: &str) -> String {
    format!("{{type:cn,Authorization:{token},Sid:{sid},src:WEB}}")
}
pub fn subscribe(event: &str, keys: &[String]) -> String {
    let mut v = json!({ "event": event, "inputtoken": keys.join(","), "ack_symbol": true });
    if event == "subscribeIndices" {
        v["auction"] = json!(false);
    }
    v.to_string()
}
/// What to add and what to drop to get from one list to the other.
pub fn change(have: &BTreeSet<String>, want: &BTreeSet<String>) -> [Vec<String>; 2] {
    [want.difference(have).cloned().collect(), have.difference(want).cloned().collect()]
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The worked example of Kotak's own guide.
    const MINI: &str = "36 00 28 1c 01 01 00 07 00 10 2d 00 00 80 26 b4 68 00 00 00 00 40 e2 01 00 32 00 00 00 00 00 00 \
        00 90 dc 01 00 77 00 00 00 b0 05 00 00 01 00 00 00 02 01 00 00 00";
    fn mini() -> Vec<u8> {
        MINI.split_whitespace().map(|h| u8::from_str_radix(h, 16).unwrap()).collect()
    }
    fn full(level: u8) -> Vec<u8> {
        let mut p = vec![0u8; 144 + 32];
        let mut put = |i: usize, v: u32| p[i..i + 4].copy_from_slice(&v.to_le_bytes());
        put(9, 71472);
        put(69, 16675);
        put(89, 1);
        put(93, 1);
        put(103, 10_715_645);
        put(152, 16670);
        put(168, 16685);
        let n = (p.len() as u16).to_le_bytes();
        p[..2].copy_from_slice(&n);
        p[2..4].copy_from_slice(&7208u16.to_le_bytes());
        (p[4], p[5]) = (2, level);
        p
    }
    #[test]
    fn kotaks_example() {
        let t = decode(&mini(), &Dividers::from([(1, 100.)]));
        assert_eq!(t, [Tick::Light { key: "nse_cm|11536".into(), ltp: 1234.56 }]);
    }
    #[test]
    fn a_batch_with_a_cut_tail() {
        let mut f = mini();
        f.extend(full(4));
        f.extend(&mini()[..20]);
        let t = decode(&f, &Dividers::new());
        assert_eq!(t.len(), 2);
        let want = Tick::Full { key: "nse_fo|71472".into(), ltp: 166.75, bid: 166.7, ask: 166.85, oi: 10715645. };
        assert_eq!(t[1], want);
        assert!(decode(&[0; 40], &Dividers::new()).is_empty());
    }
    #[test]
    fn index() {
        let mut p = vec![0u8; 87];
        p[0] = 87;
        p[2..4].copy_from_slice(&7207u16.to_le_bytes());
        p[4] = 1;
        p[17..21].copy_from_slice(&2_592_720i32.to_le_bytes());
        p[29..33].copy_from_slice(&2_601_240i32.to_le_bytes());
        p[66..74].copy_from_slice(b"Nifty 50");
        let t = decode(&p, &Dividers::new());
        assert_eq!(t, [Tick::Index { name: "Nifty 50".into(), value: 26012.4, close: 25927.2 }]);
    }
    #[test]
    fn dividers_by_name_or_number() {
        let v =
            serde_json::json!({"exchanges": {"nse_cm": {"divider": 100}, "cde_fo": {"divider": 10000000, "value": 3}}});
        assert_eq!(dividers(&v), Dividers::from([(1, 100.), (3, 1e7)]));
    }
}
