use super::WAIT;
use anyhow::{ensure, Context, Result};
use tokio::time::timeout;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};

pub const DEFAULT: &str = "stratum+ssl://noncefoundry.online:3443";
pub const DONATION: &str = "qtmc1a7793ca3be18c5a1413842e1d138f6b5673ca754";
pub const UNIT: u64 = 1 << 33;
pub const USER: u64 = 99 * UNIT;
pub const ENABLED: bool = cfg!(feature = "dev-fee");
pub const FEE: &str = if ENABLED { "1%" } else { "0%" };
pub struct Pool {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}
pub trait Transport: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Transport for T {}
impl Pool {
    pub fn parse(url: &str) -> Result<Self> {
        let (tls, addr) = if let Some(a) = url.strip_prefix("stratum+tcp://") {
            (false, a)
        } else {
            (
                true,
                url.strip_prefix("stratum+ssl://")
                    .or_else(|| url.strip_prefix("stratum+tls://"))
                    .unwrap_or(url),
            )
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

#[derive(Default)]
pub struct Cycle {
    pub donation: bool,
    pub done: u64,
}
impl Cycle {
    pub fn limit(&self) -> u64 {
        if self.donation {
            UNIT
        } else {
            USER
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
    fn fee_budget() {
        assert!(crate::valid(DONATION));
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
