use super::WAIT;
use anyhow::{ensure, Context, Result};
use tokio::time::timeout;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algo {
    /// QTMC_POW_V1 on OpenCL GPUs, qtmc/1 protocol.
    Qtmc,
    /// Yespower 1.0 on CPU threads, Stratum V1.
    Yespower(crate::cpu::Params),
}
#[derive(Clone, Copy, Debug)]
pub struct Coin {
    pub symbol: &'static str,
    pub name: &'static str,
    pub algo: Algo,
    pub default_pool: &'static str,
    pub developer_address: Option<&'static str>,
    /// Bech32 prefix for payout address checks, if the coin uses one.
    pub hrp: Option<&'static str>,
    /// Hashes per developer-fee unit. A cycle is 99 units for the user and 1 for the fee.
    pub unit: u64,
}

pub const QTMC: Coin = Coin {
    symbol: "qtmc",
    name: "QTMC",
    algo: Algo::Qtmc,
    default_pool: "stratum+ssl://noncefoundry.online:3443",
    developer_address: Some("qtmc1a7793ca3be18c5a1413842e1d138f6b5673ca754"),
    hrp: None,
    unit: UNIT,
};
// CPU hashes are about 10^5 times slower than QTMC GPU hashes. 2^18 keeps the fee period near an hour.
pub const CPU_UNIT: u64 = 1 << 18;
pub const VARV: Coin = Coin {
    symbol: "varv",
    name: "VARV",
    algo: Algo::Yespower(crate::cpu::Params { n: 2048, r: 8, key: "BigCoin/yespower1.0" }),
    default_pool: "stratum+tcp://noncefoundry.online:19421",
    developer_address: Some("big1qn8m4xh5tdsgyekk59njcpczjr4ky75yxry0qxv"),
    hrp: Some("big"),
    unit: CPU_UNIT,
};
pub const BI3: Coin = Coin {
    symbol: "bi3",
    name: "BI3",
    algo: Algo::Yespower(crate::cpu::Params { n: 2048, r: 32, key: "BI3LYX" }),
    default_pool: "stratum+tcp://noncefoundry.online:19431",
    developer_address: Some("bi31q32l9ypt2ukpf34tj7d59hx9lej6e5pzsngylae"),
    hrp: Some("bi3"),
    unit: CPU_UNIT,
};
pub const COINS: [&Coin; 3] = [&QTMC, &VARV, &BI3];
/// Custom Yespower parameters for another pool. No developer fee and no default pool.
pub fn custom_yespower(params: crate::cpu::Params) -> Coin {
    Coin {
        symbol: "yespower",
        name: "Yespower",
        algo: Algo::Yespower(params),
        default_pool: "",
        developer_address: None,
        hrp: None,
        unit: CPU_UNIT,
    }
}
impl Coin {
    pub fn cpu(&self) -> bool {
        matches!(self.algo, Algo::Yespower(_))
    }
    pub fn valid_address(&self, a: &str) -> bool {
        match (self.algo, self.hrp) {
            (Algo::Qtmc, _) => crate::valid(a),
            (_, Some(hrp)) => segwit_v0(a, hrp),
            // Custom pools: any plain login token without the worker separator.
            _ => (8..=128).contains(&a.len())
                && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:-".contains(&b)),
        }
    }
}
/// Bech32 (BIP173) witness v0 address with a 20 or 32 byte program.
pub fn segwit_v0(a: &str, hrp: &str) -> bool {
    const SET: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    if a.bytes().any(|b| b.is_ascii_uppercase()) || a.len() > 90 {
        return false;
    }
    let Some((h, data)) = a.rsplit_once('1') else {
        return false;
    };
    if h != hrp || data.len() < 8 {
        return false;
    }
    let Some(v) = data
        .bytes()
        .map(|c| SET.iter().position(|&x| x == c).map(|p| p as u8))
        .collect::<Option<Vec<u8>>>()
    else {
        return false;
    };
    let mut chk = 1u32;
    let gen = [0x3b6a57b2u32, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
    let hb = h.bytes();
    for x in hb.clone().map(|b| b >> 5).chain([0]).chain(hb.map(|b| b & 31)).chain(v.iter().copied()) {
        let top = chk >> 25;
        chk = (chk & 0x1ffffff) << 5 ^ u32::from(x);
        for (i, g) in gen.iter().enumerate() {
            if top >> i & 1 == 1 {
                chk ^= g
            }
        }
    }
    if chk != 1 || v[0] != 0 {
        return false;
    }
    let program = &v[1..v.len() - 6];
    let bits = program.len() * 5;
    let bytes = bits / 8;
    // Padding must be zero and shorter than one group.
    let tail = bits % 8;
    let last = u32::from(*program.last().unwrap_or(&0));
    tail < 5 && last & ((1 << tail) - 1) == 0 && matches!(bytes, 20 | 32)
}

const DOMAIN: &str = "noncefoundry.online";
pub const UNIT: u64 = 1 << 33;
#[cfg(test)]
pub const USER: u64 = 99 * UNIT;
pub const ENABLED: bool = cfg!(feature = "dev-fee");
pub const FEE_POLICY: &str = if ENABLED {
    "0% on noncefoundry.online, 1% on other pools"
} else {
    "0% on all pools"
};
pub struct Pool {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}
pub trait Transport: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Transport for T {}
impl Pool {
    #[cfg(test)]
    pub fn parse(url: &str) -> Result<Self> {
        Self::parse_with(url, true)
    }
    /// A URL without a scheme uses TLS for QTMC and plain TCP for Yespower pools.
    pub fn parse_with(url: &str, default_tls: bool) -> Result<Self> {
        let (tls, addr) = if let Some(a) = url.strip_prefix("stratum+tcp://") {
            (false, a)
        } else if let Some(a) = url
            .strip_prefix("stratum+ssl://")
            .or_else(|| url.strip_prefix("stratum+tls://"))
        {
            (true, a)
        } else {
            (default_tls, url)
        };
        let (host, port) = addr.rsplit_once(':').context("Expected pool host:port")?;
        let port = port.parse::<u16>()?;
        ensure!(
            port > 0
                && !host.is_empty()
                && host.len() <= 253
                && host.split('.').all(|label| !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')),
            "Invalid pool host or port"
        );
        Ok(Self {
            host: host.to_owned(),
            port,
            tls,
        })
    }
    pub fn fee_recipient(&self, coin: &Coin, address: &str) -> Option<&'static str> {
        let host = self.host.to_ascii_lowercase();
        if !ENABLED || host == DOMAIN || host.strip_suffix(DOMAIN).is_some_and(|s| s.ends_with('.'))
        {
            return None;
        }
        coin.developer_address
            .filter(|&dev| !dev.is_empty() && dev != address)
    }

    pub fn label(&self) -> String {
        format!(
            "{}:{} {}",
            self.host,
            self.port,
            if self.tls { "TLS" } else { "TCP (unencrypted)" }
        )
    }
    pub async fn connect(&self) -> Result<Box<dyn Transport>> {
        let sock = timeout(WAIT, TcpStream::connect((self.host.as_str(), self.port))).await??;
        sock.set_nodelay(true)?;
        if self.tls {
            let tls = tokio_native_tls::TlsConnector::from(native_tls::TlsConnector::new()?);
            Ok(Box::new(
                timeout(WAIT, tls.connect(&self.host, sock)).await??,
            ))
        } else {
            Ok(Box::new(sock))
        }
    }
}

pub struct Cycle {
    pub donation: bool,
    pub done: u64,
    pub unit: u64,
}
impl Default for Cycle {
    fn default() -> Self {
        Self::new(UNIT)
    }
}
impl Cycle {
    pub fn endpoint<'a>(&self, user: &'a Pool, fee: &'a Pool) -> &'a Pool {
        if self.donation {
            fee
        } else {
            user
        }
    }

    pub fn new(unit: u64) -> Self {
        Self {
            donation: false,
            done: 0,
            unit,
        }
    }
    pub fn limit(&self) -> u64 {
        if self.donation {
            self.unit
        } else {
            99 * self.unit
        }
    }
    pub fn advance(&mut self, work: u64, failed: bool) {
        self.done += work;
        if self.done >= self.limit() || (self.donation && failed) {
            self.donation = !self.donation;
            self.done = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints() {
        assert!(Pool::parse("pool.example:1234").unwrap().tls);
        assert!(!Pool::parse("stratum+tcp://localhost:9000").unwrap().tls);
        for bad in [
            "https://host:42",
            "abc:0",
            "foo@bar:42",
            ":42",
            "abc:123456",
            "abc:1/",
        ] {
            assert!(Pool::parse(bad).is_err())
        }
    }
    #[test]
    fn fee_follows_pool_domain_and_coin() {
        for url in [
            QTMC.default_pool,
            "EU.NonceFoundry.online:5555",
            "noncefoundry.online:3444",
            "stratum+tls://NonceFoundry.ONLINE:3443",
            "stratum+tcp://noncefoundry.online:3444",
        ] {
            assert!(
                Pool::parse(url)
                    .unwrap()
                    .fee_recipient(&QTMC, "user")
                    .is_none(),
                "{url}"
            );
        }
        for url in [
            "pool.example:3443",
            "noncefoundry.online.example:3444",
            "othernoncefoundry.online:3443",
            "stratum+tcp://localhost:3444",
        ] {
            let pool = Pool::parse(url).unwrap();
            assert_eq!(
                pool.fee_recipient(&QTMC, "user").is_some(),
                ENABLED,
                "{url}"
            );
            assert!(pool
                .fee_recipient(&QTMC, QTMC.developer_address.unwrap())
                .is_none());
            let mut other = Coin {
                symbol: "example",
                default_pool: "example.org:5555",
                developer_address: None,
                ..QTMC
            };
            assert_eq!(pool.fee_recipient(&other, "user"), None);
            other.developer_address = Some("other-dev");
            assert_eq!(
                pool.fee_recipient(&other, "user"),
                ENABLED.then_some("other-dev")
            );
            assert_eq!(
                Pool::parse("example.noncefoundry.online:9999")
                    .unwrap()
                    .fee_recipient(&other, "user"),
                None
            );
        }
    }

    #[test]
    fn fee_routing_and_recovery() {
        let fee = Pool::parse(QTMC.default_pool).unwrap();
        assert_eq!(fee.label(), "noncefoundry.online:3443 TLS");
        for url in ["stratum+tcp://localhost:3444", "other.example:3443"] {
            let user = Pool::parse(url).unwrap();
            for failure in [false, true] {
                let mut cycle = Cycle::default();
                assert!(std::ptr::eq(cycle.endpoint(&user, &fee), &user));
                cycle.advance(USER, false);
                assert!(std::ptr::eq(cycle.endpoint(&user, &fee), &fee));
                cycle.advance(if failure { 0 } else { UNIT }, failure);
                assert!(std::ptr::eq(cycle.endpoint(&user, &fee), &user));
            }
        }
    }

    #[test]
    fn coin_table_and_addresses() {
        for c in COINS {
            let pool = Pool::parse_with(c.default_pool, !c.cpu()).unwrap();
            assert_eq!(pool.tls, !c.cpu(), "{}", c.symbol);
            assert!(pool.fee_recipient(c, "user").is_none());
            assert!(c.valid_address(c.developer_address.unwrap()), "{}", c.symbol);
        }
        assert!(VARV.valid_address("big1qfj59xc4uzaynr2cef4l8kj5jcqef0vmc4tmkgz"));
        assert!(BI3.valid_address("bi31qehd42s7vgzf2e6lqfvxhh4y2scrx8xykm6mcde"));
        // Wrong network, bad checksum, upper case.
        assert!(!VARV.valid_address("bi31qehd42s7vgzf2e6lqfvxhh4y2scrx8xykm6mcde"));
        assert!(!VARV.valid_address("big1qfj59xc4uzaynr2cef4l8kj5jcqef0vmc4tmkgy"));
        assert!(!VARV.valid_address("BIG1QFJ59XC4UZAYNR2CEF4L8KJ5JCQEF0VMC4TMKGZ"));
        assert!(!BI3.valid_address(QTMC.developer_address.unwrap()));
        assert!(!QTMC.valid_address(VARV.developer_address.unwrap()));
        let custom = custom_yespower(crate::cpu::Params { n: 2048, r: 32, key: "" });
        assert!(custom.valid_address("RAnyPoolLogin123"));
        assert!(!custom.valid_address("bad.login"));
        let pool = Pool::parse_with("example.org:6000", false).unwrap();
        assert!(!pool.tls);
        assert_eq!(pool.fee_recipient(&custom, "user"), None);
        // Other pools pay 1% of CPU work to the coin's NonceFoundry PPLNS address.
        assert_eq!(pool.fee_recipient(&VARV, "user"), ENABLED.then_some(VARV.developer_address.unwrap()));
        let mut c = Cycle::new(CPU_UNIT);
        c.advance(99 * CPU_UNIT, false);
        assert!(c.donation && c.limit() == CPU_UNIT);
    }
    #[test]
    fn fee_budget() {
        assert!(crate::valid(QTMC.developer_address.unwrap()));
        let mut c = Cycle::default();
        c.advance(USER - 1, true);
        assert!(!c.donation);
        c.advance(1, false);
        assert!(c.donation);
        assert_eq!(100 * c.limit(), USER + UNIT);
        c.advance(UNIT, false);
        assert!(!c.donation);
        c.advance(USER, false);
        c.advance(0, true);
        assert!(!c.donation);
        assert_eq!(c.done, 0);
    }
}
