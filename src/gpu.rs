use anyhow::{anyhow, ensure, Context as _, Result};
use opencl3::{
    command_queue::CommandQueue,
    context::Context,
    device::{get_all_devices, Device, CL_DEVICE_TYPE_GPU},
    kernel::{ExecuteKernel, Kernel},
    memory::{Buffer, CL_MEM_READ_ONLY, CL_MEM_READ_WRITE},
    program::Program,
    types::CL_BLOCKING,
};
use sha3::{Digest, Sha3_256};
use std::{ptr::null_mut, sync::OnceLock};
pub fn devices() -> Result<Vec<Device>> {
    Ok(get_all_devices(CL_DEVICE_TYPE_GPU)?
        .into_iter()
        .map(Device::new)
        .filter(|d| matches!(d.vendor_id(), Ok(0x1002 | 0x10de)))
        .collect())
}
pub struct Gpu {
    queue: CommandQueue,
    job: Buffer<u8>,
    hit: Buffer<u32>,
    digest: Buffer<u8>,
    kernel: Kernel,
    prefix: [u8; 127],
    target: [u8; 32],
    pub name: String,
    pub batch: usize,
    group: usize,
}
pub fn hash(p: &[u8; 127], n: u64) -> [u8; 32] {
    Sha3_256::new()
        .chain_update(p)
        .chain_update(n.to_le_bytes())
        .finalize()
        .into()
}
impl Gpu {
    pub fn select(d: &Device, portable: bool, tune: bool) -> Result<Self> {
        let init = |portable, unroll, flags| -> Result<Self> {
            let mut gpu = Self::new(d, portable, unroll, flags)?;
            gpu.verify()?;
            Ok(gpu)
        };
        let mut fallback = false;
        let mut best = match init(portable, 24, "") {
            Ok(g) => g,
            Err(e) if !portable => {
                eprintln!("Optimized kernel failed ({e}). Checking portable mode.");
                fallback = true;
                init(true, 24, "")?
            }
            Err(e) => return Err(e),
        };
        if portable || !tune || d.vendor_id()? != 0x10de {
            return Ok(best);
        }
        // Warm up boost clocks before measuring the first profile.
        let warm = std::time::Instant::now();
        while warm.elapsed().as_millis() < 400 {
            best.scan(0, best.batch, false)?;
        }
        let mut speed = match best.tune_groups(d) {
            Ok(rate) => rate,
            Err(e) if !fallback => {
                eprintln!("NVIDIA tuning failed ({e}). Retrying portable mode.");
                fallback = true;
                best = init(true, 24, "")?;
                best.tune_groups(d)?
            }
            Err(e) => return Err(e),
        };
        let mut label = if fallback { "OpenCL / 24" } else { "LOP3 / 24" };
        let fast = "-DNV_SHF -DNV_XOR -DSPLIT_LAST";
        for (plain, rounds, flags, name) in [
            (false, 23, fast, "SHF + LOP3 / 23"),
            (false, 8, fast, "SHF + LOP3 / 8"),
            (false, 4, fast, "SHF + LOP3 / 4"),
            (false, 24, "-DNV_SHF", "SHF / 24"),
            (false, 23, "-DSPLIT_LAST", "LOP3 / 23"),
            (false, 12, "", "LOP3 / 12"),
            (false, 6, "", "LOP3 / 6"),
            (true, 24, "", "OpenCL / 24"),
        ] {
            if fallback && plain {
                continue;
            }
            println!("Testing {name}");
            match init(plain, rounds, flags).and_then(|mut g| Ok((g.tune_groups(d)?, g))) {
                Ok((rate, g)) if rate > speed * 1.01 => {
                    best = g;
                    speed = rate;
                    label = name;
                }
                Err(e) => eprintln!("Skipping {name}: {e}"),
                _ => {}
            }
        }
        println!(
            "Selected {label}   WG {}   batch {}   {speed:.2} MH/s",
            best.group, best.batch
        );
        Ok(best)
    }
    fn tune_groups(&mut self, d: &Device) -> Result<f64> {
        let limit = self.kernel.get_work_group_size(d.id())?;
        let mut choice = (0., self.group);
        let baseline = self.group;
        for group in [256, 128, 64, 512, 32] {
            if group > limit {
                continue;
            }
            self.group = group;
            let trial = (|| -> Result<f64> {
                self.scan(0, 4096, true)?;
                self.scan(0, self.batch, false)?;
                let mut samples = [0.; 3];
                for rate in &mut samples {
                    let start = std::time::Instant::now();
                    let mut count = 0u64;
                    while start.elapsed().as_millis() < 120 {
                        self.scan(count & 0xffffffff, self.batch, false)?;
                        count += self.batch as u64;
                    }
                    *rate = count as f64 / start.elapsed().as_secs_f64() / 1e6;
                }
                samples.sort_by(f64::total_cmp);
                Ok(samples[1])
            })();
            if let Ok(rate) = trial {
                println!("  WG {group:3}   {rate:.2} MH/s");
                if rate > choice.0 * 1.01 {
                    choice = (rate, group)
                }
            }
        }
        self.group = baseline;
        ensure!(choice.0 > 0., "No working NVIDIA group");
        self.group = choice.1;
        self.verify()?;
        Ok(choice.0)
    }
    fn new(d: &Device, portable: bool, unroll: usize, flags: &str) -> Result<Self> {
        ensure!(d.endian_little()?, "Little-endian GPU required");
        let ctx = Context::from_device(d)?;
        let queue = CommandQueue::create_default(&ctx, 0)?;
        let amd = d.vendor_id()? == 0x1002
            && !portable
            && d.extensions()?
                .split_whitespace()
                .any(|e| e == "cl_amd_media_ops");
        let nv = d.vendor_id()? == 0x10de && !portable;
        let opts = if nv {
            "-DALL_HITS -DNV_LOP"
        } else if amd {
            "-DALL_HITS -DUSE_AMD"
        } else {
            "-DALL_HITS"
        };
        let source = include_str!("../search.cl")
            .replace("#pragma unroll 24", &format!("#pragma unroll {unroll}"));
        let opts = format!("{opts} {flags}");
        let prog = Program::create_and_build_from_source(&ctx, &source, opts.trim())
            .map_err(|e| anyhow!("{e}"))?;
        let kernel = Kernel::create(&prog, "search")?;
        let limit = kernel.get_work_group_size(d.id())?;
        let group = [256, 128, 64, 32, 16, 8, 4, 2, 1]
            .into_iter()
            .find(|&n| n <= limit && (nv || n <= 128))
            .context("Invalid group limit")?;
        let name = match d.name()?.as_str() {
            "gfx1201" => "AMD Radeon RX 9070 series".to_string(),
            n => n.to_string(),
        };
        println!(
            "GPU  {}   |   {}   |   WG {}   |   Unroll {unroll}",
            name,
            if nv {
                "NVIDIA LOP3"
            } else if amd {
                "AMD media ops"
            } else {
                "OpenCL portable"
            },
            group
        );
        // Fixed allocation sizes match search.cl: 20 words, count + 128 hits, digest.
        unsafe {
            Ok(Self {
                queue,
                job: Buffer::create(&ctx, CL_MEM_READ_ONLY, 160, null_mut())?,
                hit: Buffer::create(&ctx, CL_MEM_READ_WRITE, 129, null_mut())?,
                digest: Buffer::create(&ctx, CL_MEM_READ_WRITE, 32, null_mut())?,
                kernel,
                prefix: [0; 127],
                target: [0; 32],
                name,
                batch: 1 << 18,
                group,
            })
        }
    }
    pub fn load(&mut self, p: [u8; 127], target: [u8; 32]) -> Result<()> {
        let mut buf = [0u8; 160];
        buf[..127].copy_from_slice(&p);
        for (dst, src) in buf[128..].chunks_exact_mut(8).zip(target.chunks_exact(8)) {
            dst.copy_from_slice(src);
            dst.reverse();
        }
        unsafe {
            self.queue
                .enqueue_write_buffer(&mut self.job, CL_BLOCKING, 0, &buf, &[])?;
        }
        self.prefix = p;
        self.target = target;
        Ok(())
    }
    pub fn scan(&mut self, base: u64, size: usize, trace: bool) -> Result<Vec<u64>> {
        ensure!(
            size.is_power_of_two()
                && size <= 1 << 26
                && (base & 0xffffffff) + size as u64 <= 1 << 32,
            "Invalid suffix range"
        );
        let mut out = [0u32; 129];
        // In-order queue and blocking host transfers keep buffers alive through execution.
        unsafe {
            // Queue the counter reset ahead of the kernel without a host round trip.
            if self
                .queue
                .enqueue_fill_buffer(&mut self.hit, &[0u32], 0, 4, &[])
                .is_err()
            {
                self.queue
                    .enqueue_write_buffer(&mut self.hit, CL_BLOCKING, 0, &[0], &[])?;
            }
            ExecuteKernel::new(&self.kernel)
                .set_arg(&self.job)
                .set_arg(&base)
                .set_arg(&self.hit)
                .set_arg(&self.digest)
                .set_arg(&(trace as u32))
                .set_global_work_size(size)
                .set_local_work_size(size.min(self.group))
                .enqueue_nd_range(&self.queue)?;
            self.queue
                .enqueue_read_buffer(&self.hit, CL_BLOCKING, 0, &mut out, &[])?;
            if trace {
                let mut buf = [0u8; 32];
                self.queue
                    .enqueue_read_buffer(&self.digest, CL_BLOCKING, 0, &mut buf, &[])?;
                ensure!(buf == hash(&self.prefix, base), "GPU digest mismatch");
            }
        }
        if out[0] > 128 {
            ensure!(size > 128, "Invalid device count");
            let half = size / 2;
            let mut v = self.scan(base, half, false)?;
            v.extend(self.scan(base + half as u64, half, false)?);
            return Ok(v);
        }
        let mut hits = Vec::new();
        for &i in &out[1..1 + out[0] as usize] {
            ensure!((i as usize) < size, "GPU index");
            let n = base + i as u64;
            ensure!(hash(&self.prefix, n) <= self.target, "Invalid GPU share");
            hits.push(n)
        }
        hits.sort_unstable();
        Ok(hits)
    }
    pub fn verify(&mut self) -> Result<()> {
        let v: Vec<_> = include_str!("vector.txt").split_whitespace().collect();
        let mut p = [0u8; 127];
        hex::decode_to_slice(v[0], &mut p)?;
        p.reverse();
        let n = u64::from_str_radix(v[1], 16)?;
        ensure!(hex::encode(hash(&p, n)) == v[2], "Block 1 fixture");
        self.load(p, p[95..].try_into()?)?;
        ensure!(
            self.scan(n - 4095, 4096, true)?.contains(&n),
            "Block 1 nonce"
        );
        let base = 0xaabbccddffff0000;
        let mut t = [255; 32];
        t[0] = 0;
        t[1] = 63;
        self.load(p, t)?;
        // All tuning profiles share the same fixed CPU reference vector.
        static EXPECTED: OnceLock<Vec<u64>> = OnceLock::new();
        let expected = EXPECTED.get_or_init(|| {
            (base..=base + 65535)
                .filter(|&n| hash(&p, n) <= t)
                .collect()
        });
        ensure!(
            *expected == self.scan(base, 65536, true)?,
            "Prefix or target mismatch"
        );
        // Equal leading words must fall through to the final target word.
        let mut exact = hash(&p, n);
        self.load(p, exact)?;
        ensure!(self.scan(n, 1, false)? == [n], "Exact target");
        exact[31] -= 1;
        self.load(p, exact)?;
        ensure!(self.scan(n, 1, false)?.is_empty(), "Below target");
        self.load(p, [0; 32])?;
        println!(
            "PASS  Block 1  |  {} matching shares  |  65,536 CPU checks",
            expected.len()
        );
        loop {
            let start = std::time::Instant::now();
            self.scan(0, self.batch, false)?;
            if start.elapsed().as_millis() >= 10 || self.batch >= 1 << 25 {
                break;
            }
            self.batch *= 2;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires an OpenCL GPU"]
    fn split_round_matches_cpu() -> Result<()> {
        let devices = devices()?;
        let d = devices.first().ok_or_else(|| anyhow!("No GPU"))?;
        for rounds in [4, 8, 23] {
            let mut g = Gpu::new(d, true, rounds, "-DSPLIT_LAST")?;
            g.verify()?;
            let p = [0x5a; 127];
            g.load(p, [255; 32])?;
            let base = u64::MAX - 511;
            ensure!(
                g.scan(base, 512, false)? == (base..=u64::MAX).collect::<Vec<_>>(),
                "Lost shares"
            );
        }
        Ok(())
    }
}
