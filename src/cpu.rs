//! Yespower 1.0 CPU mining for Stratum V1 pools (VARV, BI3 and custom parameters).
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc, RwLock,
};

extern "C" {
    fn nfm_yespower_new() -> *mut std::ffi::c_void;
    fn nfm_yespower_hash(
        local: *mut std::ffi::c_void,
        data: *const u8,
        len: usize,
        n: u32,
        r: u32,
        pers: *const u8,
        perslen: usize,
        out: *mut u8,
    ) -> i32;
    fn nfm_yespower_free(local: *mut std::ffi::c_void);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub n: u32,
    pub r: u32,
    pub key: &'static str,
}
impl Params {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.n.is_power_of_two() && (1024..=1 << 20).contains(&self.n),
            "Yespower N must be a power of two from 1024"
        );
        ensure!((1..=64).contains(&self.r), "Yespower r must be 1 to 64");
        ensure!(self.key.len() <= 128, "Yespower key is too long");
        Ok(())
    }
    pub fn label(&self) -> String {
        if self.key.is_empty() {
            format!("N {} · r {}", self.n, self.r)
        } else {
            format!("N {} · r {} · {}", self.n, self.r, self.key)
        }
    }
}

/// Scratch memory owned by one thread.
pub struct Hasher(*mut std::ffi::c_void);
// SAFETY: the region is used by exactly one thread at a time and freed once.
unsafe impl Send for Hasher {}
impl Hasher {
    pub fn new() -> Result<Self> {
        // SAFETY: returns an owned allocation or null.
        let p = unsafe { nfm_yespower_new() };
        ensure!(!p.is_null(), "Yespower memory allocation failed");
        Ok(Self(p))
    }
    /// Raw 32-byte digest. Interpreted as a little-endian 256-bit number.
    pub fn hash(&mut self, p: &Params, header: &[u8; 80]) -> Result<[u8; 32]> {
        let mut out = [0u8; 32];
        // SAFETY: valid pointers and lengths. The C side keeps no references.
        let rc = unsafe {
            nfm_yespower_hash(
                self.0,
                header.as_ptr(),
                header.len(),
                p.n,
                p.r,
                p.key.as_ptr(),
                p.key.len(),
                out.as_mut_ptr(),
            )
        };
        ensure!(rc == 0, "Yespower hash failed");
        Ok(out)
    }
}
impl Drop for Hasher {
    fn drop(&mut self) {
        // SAFETY: allocated by nfm_yespower_new and freed exactly once.
        unsafe { nfm_yespower_free(self.0) }
    }
}

pub fn sha256d(data: &[u8]) -> [u8; 32] {
    Sha256::digest(Sha256::digest(data)).into()
}

/// Yespower pools use the YiiMP / cpuminer-opt convention: the share target is
/// diff1 / (difficulty / 65536), where diff1 is 0xffff * 2^208.
pub const TARGET_FACTOR: f64 = 65536.0;
/// Little-endian 256-bit share target for a Stratum difficulty.
pub fn target(difficulty: f64) -> Result<[u8; 32]> {
    ensure!(
        difficulty.is_finite() && difficulty > 0.,
        "invalid share difficulty"
    );
    let value = 65535.0 * 2f64.powi(208) * TARGET_FACTOR / difficulty;
    let mut t = [0u8; 32];
    if value >= 2f64.powi(256) {
        return Ok([0xff; 32]);
    }
    // Exact for the binary64 value: mantissa bits placed at their exponent.
    let bits = value.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    ensure!(exp > 0, "share difficulty out of range");
    let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
    let shift = exp - 1075;
    for i in 0..53i32 {
        if mantissa >> i & 1 == 1 {
            let pos = i + shift;
            if (0..256).contains(&pos) {
                t[pos as usize / 8] |= 1 << (pos % 8);
            }
        }
    }
    Ok(t)
}
/// Compare little-endian 256-bit numbers.
pub fn meets(hash: &[u8; 32], target: &[u8; 32]) -> bool {
    hash.iter().rev().cmp(target.iter().rev()).is_le()
}

/// One Stratum V1 job, ready to hash.
#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    pub prev: [u8; 32],
    pub coinb1: Vec<u8>,
    pub coinb2: Vec<u8>,
    pub branches: Vec<[u8; 32]>,
    pub version: u32,
    pub bits: u32,
    pub time: u32,
    pub ntime: String,
    pub height: Option<u64>,
}
fn hex32(v: &serde_json::Value) -> Result<[u8; 32]> {
    let mut w = [0; 32];
    hex::decode_to_slice(v.as_str().context("missing hex field")?, &mut w)?;
    Ok(w)
}
fn be32(v: &serde_json::Value) -> Result<u32> {
    let s = v.as_str().context("missing hex word")?;
    ensure!(s.len() == 8, "expected 4-byte hex word");
    Ok(u32::from_str_radix(s, 16)?)
}
impl Job {
    /// mining.notify params: job, prevhash, coinb1, coinb2, branches, version, nbits, ntime, clean.
    pub fn parse(a: &serde_json::Value) -> Result<Self> {
        let mut prev = hex32(&a[1])?;
        // Stratum sends the previous hash with each 4-byte word reversed.
        for w in prev.chunks_exact_mut(4) {
            w.reverse();
        }
        let coinb1 = hex::decode(a[2].as_str().context("coinb1")?)?;
        let coinb2 = hex::decode(a[3].as_str().context("coinb2")?)?;
        ensure!(coinb1.len() + coinb2.len() < 16384, "coinbase too large");
        let branches = a[4]
            .as_array()
            .context("merkle branches")?
            .iter()
            .map(hex32)
            .collect::<Result<Vec<_>>>()?;
        ensure!(branches.len() <= 32, "too many merkle branches");
        let id = a[0].as_str().context("job id")?;
        ensure!(!id.is_empty() && id.len() <= 128, "invalid job id");
        Ok(Self {
            id: id.to_owned(),
            prev,
            height: coinbase_height(&coinb1),
            coinb1,
            coinb2,
            branches,
            version: be32(&a[5])?,
            bits: be32(&a[6])?,
            time: be32(&a[7])?,
            ntime: a[7].as_str().unwrap_or_default().to_owned(),
        })
    }
    /// First 76 header bytes for one extranonce pair. The nonce follows.
    pub fn header(&self, extranonce1: &[u8], extranonce2: &[u8]) -> [u8; 80] {
        let mut coinbase = self.coinb1.clone();
        coinbase.extend_from_slice(extranonce1);
        coinbase.extend_from_slice(extranonce2);
        coinbase.extend_from_slice(&self.coinb2);
        let mut root = sha256d(&coinbase);
        for b in &self.branches {
            let mut pair = [0u8; 64];
            pair[..32].copy_from_slice(&root);
            pair[32..].copy_from_slice(b);
            root = sha256d(&pair);
        }
        let mut h = [0u8; 80];
        h[..4].copy_from_slice(&self.version.to_le_bytes());
        h[4..36].copy_from_slice(&self.prev);
        h[36..68].copy_from_slice(&root);
        h[68..72].copy_from_slice(&self.time.to_le_bytes());
        h[72..76].copy_from_slice(&self.bits.to_le_bytes());
        h
    }
}
/// BIP34 height from the coinbase script, if present. Display only.
fn coinbase_height(coinb1: &[u8]) -> Option<u64> {
    // version(4) inputs(1) prevout(36) script length(1), then the height push.
    let n = *coinb1.get(42)? as usize;
    if !(1..=8).contains(&n) {
        return None;
    }
    let mut v = [0u8; 8];
    v[..n].copy_from_slice(coinb1.get(43..43 + n)?);
    Some(u64::from_le_bytes(v))
}

/// Work shared with the hashing threads. A new generation cancels older work.
pub struct Work {
    pub generation: u64,
    pub job: Job,
    pub extranonce1: Vec<u8>,
    pub extranonce2_size: usize,
    pub target: [u8; 32],
}
pub struct Share {
    pub generation: u64,
    pub job: String,
    pub extranonce2: String,
    pub ntime: String,
    pub nonce: u32,
}
pub struct Miner {
    pub work: Arc<RwLock<Option<Arc<Work>>>>,
    pub hashes: Arc<AtomicU64>,
    pub shares: mpsc::Receiver<Share>,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}
impl Miner {
    pub fn start(params: Params, count: usize) -> Result<Self> {
        params.validate()?;
        ensure!((1..=256).contains(&count), "Threads must be 1 to 256");
        let work: Arc<RwLock<Option<Arc<Work>>>> = Arc::default();
        let hashes = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, shares) = mpsc::channel();
        let mut threads = Vec::new();
        for index in 0..count {
            let (work, hashes, stop, tx) = (work.clone(), hashes.clone(), stop.clone(), tx.clone());
            let mut hasher = Hasher::new()?;
            threads.push(std::thread::Builder::new().name(format!("yespower-{index}")).spawn(
                move || {
                    let mut current: Option<Arc<Work>> = None;
                    let mut header = [0u8; 80];
                    let mut nonce = 0u32;
                    let mut extranonce2 = Vec::new();
                    let mut roll = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        let latest = work.read().unwrap().clone();
                        let Some(w) = latest else {
                            std::thread::sleep(std::time::Duration::from_millis(50));
                            continue;
                        };
                        let fresh = current.as_ref().is_none_or(|c| c.generation != w.generation);
                        if fresh || nonce == u32::MAX {
                            // Each thread owns its own extranonce2 space: thread index, then a roll counter.
                            roll = if fresh { 0 } else { roll + 1 };
                            let value = (roll << 8 | index as u64).to_le_bytes();
                            extranonce2 = value[..w.extranonce2_size.min(8)].to_vec();
                            extranonce2.resize(w.extranonce2_size, 0);
                            header = w.job.header(&w.extranonce1, &extranonce2);
                            nonce = 0;
                            current = Some(w.clone());
                        }
                        let w = current.as_ref().unwrap();
                        for _ in 0..16 {
                            header[76..].copy_from_slice(&nonce.to_le_bytes());
                            match hasher.hash(&params, &header) {
                                Ok(h) => {
                                    if meets(&h, &w.target) {
                                        let _ = tx.send(Share {
                                            generation: w.generation,
                                            job: w.job.id.clone(),
                                            extranonce2: hex::encode(&extranonce2),
                                            ntime: w.job.ntime.clone(),
                                            nonce,
                                        });
                                    }
                                }
                                Err(e) => {
                                    eprintln!("{e}");
                                    stop.store(true, Ordering::Relaxed);
                                    return;
                                }
                            }
                            hashes.fetch_add(1, Ordering::Relaxed);
                            if nonce == u32::MAX {
                                break;
                            }
                            nonce += 1;
                        }
                    }
                },
            )?);
        }
        Ok(Self {
            work,
            hashes,
            shares,
            stop,
            threads,
        })
    }
    pub fn threads(&self) -> usize {
        self.threads.len()
    }
    pub fn set(&self, w: Option<Arc<Work>>) {
        *self.work.write().unwrap() = w;
    }
}
impl Drop for Miner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
pub fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}
/// Yespower slows down once the scratch regions of all threads overflow the cache.
/// Each hash uses 128 * N * r bytes (VARV 2 MiB, BI3 8 MiB).
pub fn auto_threads(p: &Params) -> usize {
    let logical = default_threads();
    let per_hash = 128 * u64::from(p.n) * u64::from(p.r);
    match l3_bytes() {
        // Measured on Zen: the best rate is near twice the threads that fit in L3 alone,
        // since L2 holds part of each region and only part of it is hot at a time.
        Some(l3) => ((2 * l3 / per_hash) as usize).clamp(1, logical),
        _ => logical,
    }
}
#[cfg(target_os = "linux")]
fn l3_bytes() -> Option<u64> {
    // Sum distinct L3 instances (one per CCD or socket).
    let mut seen = std::collections::BTreeMap::new();
    for cpu in std::fs::read_dir("/sys/devices/system/cpu").ok()?.flatten() {
        let dir = cpu.path().join("cache/index3");
        let (Ok(size), Ok(ids)) = (
            std::fs::read_to_string(dir.join("size")),
            std::fs::read_to_string(dir.join("shared_cpu_list")),
        ) else {
            continue;
        };
        let size = size.trim();
        let kib: u64 = size.strip_suffix('K').unwrap_or(size).parse().ok()?;
        seen.insert(ids.trim().to_owned(), kib * 1024);
    }
    let total: u64 = seen.values().sum();
    (total > 0).then_some(total)
}
#[cfg(windows)]
fn l3_bytes() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformation, RelationCache, SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
    };
    let mut len = 0u32;
    // SAFETY: the first call reports the buffer size; the second fills it.
    unsafe {
        GetLogicalProcessorInformation(std::ptr::null_mut(), &mut len);
        let n = len as usize / std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
        let mut buf: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> = Vec::with_capacity(n);
        if n == 0 || GetLogicalProcessorInformation(buf.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        buf.set_len(len as usize / std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>());
        let total: u64 = buf
            .iter()
            .filter(|i| i.Relationship == RelationCache && i.Anonymous.Cache.Level == 3)
            .map(|i| u64::from(i.Anonymous.Cache.Size))
            .sum();
        (total > 0).then_some(total)
    }
}
#[cfg(not(any(windows, target_os = "linux")))]
fn l3_bytes() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    // Consensus vectors shared with the NonceFoundry pool: header bytes 0..80.
    #[test]
    fn consensus_vectors() -> Result<()> {
        let header: [u8; 80] = std::array::from_fn(|i| i as u8);
        let mut h = Hasher::new()?;
        for (p, raw) in [
            (
                Params { n: 2048, r: 8, key: "BigCoin/yespower1.0" },
                "757a410daff6f040692bdb64ff06bf6f00b95de24b9616f66e70ef6c7087e1e3",
            ),
            (
                Params { n: 2048, r: 32, key: "BI3LYX" },
                "0a4d406fce572a075a0425fab49e993b3bcdcf2bf68af6a7c93986ab192b4a31",
            ),
        ] {
            assert_eq!(hex::encode(h.hash(&p, &header)?), raw);
        }
        Ok(())
    }
    #[test]
    fn targets_follow_pool_bits() -> Result<()> {
        // The pool sends 2^(bits-32) * 65535 for a target of 2^(256-bits).
        for bits in [6, 9, 15, 24, 40] {
            let t = target(2f64.powi(bits - 32) * 65535.0)?;
            let mut expect = [0u8; 32];
            let pos = (256 - bits) as usize;
            expect[pos / 8] = 1 << (pos % 8);
            assert_eq!(t, expect, "bits {bits}");
        }
        let mut below = [0u8; 32];
        below[31] = 0x01;
        assert!(meets(&below, &target(2f64.powi(6 - 32) * 65535.0)?));
        below[31] = 0x04; // exactly the target: accepted
        assert!(meets(&below, &target(2f64.powi(6 - 32) * 65535.0)?));
        below[0] = 1; // one above the target
        assert!(!meets(&below, &target(2f64.powi(6 - 32) * 65535.0)?));
        assert_eq!(target(1e-30)?, [0xff; 32]);
        assert!(target(0.).is_err());
        Ok(())
    }
    #[test]
    fn job_header_matches_pool_layout() -> Result<()> {
        // Same layout as the pool: prevhash word swap, coinbase merkle leaf, LE fields.
        let prev: Vec<u8> = (0..32).collect();
        let mut swapped = prev.clone();
        for w in swapped.chunks_exact_mut(4) {
            w.reverse();
        }
        let branch = [9u8; 32];
        let a = json!(["job1", hex::encode(&swapped), "0100", "ff00", [hex::encode(branch)], "20000000", "1e00ffff", "6555aabb", true]);
        let job = Job::parse(&a)?;
        let h = job.header(&[1, 2, 3, 4], &[5, 6, 7, 8]);
        assert_eq!(&h[4..36], &prev[..]);
        let leaf = sha256d(&[1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0xff, 0]);
        let mut pair = [0u8; 64];
        pair[..32].copy_from_slice(&leaf);
        pair[32..].copy_from_slice(&branch);
        assert_eq!(&h[36..68], &sha256d(&pair));
        assert_eq!(&h[..4], &0x20000000u32.to_le_bytes());
        assert_eq!(&h[68..72], &0x6555aabbu32.to_le_bytes());
        assert_eq!(&h[72..76], &0x1e00ffffu32.to_le_bytes());
        assert_eq!(job.ntime, "6555aabb");
        Ok(())
    }
    #[test]
    fn bip34_height() {
        let mut c = vec![0u8; 42];
        c.extend([3, 0x49, 0x63, 0x00]);
        assert_eq!(coinbase_height(&c), Some(0x6349));
        assert_eq!(coinbase_height(&[0; 10]), None);
    }
}
