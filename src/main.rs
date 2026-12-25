mod cpu;
mod dashboard;
mod gpu;
mod pool;
mod ranges;
use anyhow::{bail, ensure, Context, Result};
use futures_util::StreamExt;
use gpu::Gpu;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, IsTerminal, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    time::{sleep, timeout},
};
use tokio_util::codec::{FramedRead, LinesCodec};
const RANGE: u64 = 1 << 32;
const WAIT: Duration = Duration::from_secs(10);

fn word(v: &Value) -> Result<[u8; 32]> {
    let mut w = [0; 32];
    hex::decode_to_slice(v.as_str().context("missing hex field")?, &mut w)?;
    Ok(w)
}
fn header(a: &Value) -> Result<[u8; 127]> {
    let mut p = [0u8; 127];
    p[..11].copy_from_slice(b"QTMC_POW_V1");
    let v = u32::try_from(a[1].as_u64().context("version")?)?;
    p[11..15].copy_from_slice(&v.to_le_bytes());
    p[15..23].copy_from_slice(&a[2].as_u64().context("height")?.to_le_bytes());
    p[23..55].copy_from_slice(&word(&a[3])?);
    p[55..87].copy_from_slice(&word(&a[4])?);
    p[87..95].copy_from_slice(&a[5].as_u64().context("timestamp")?.to_le_bytes());
    p[95..].copy_from_slice(&word(&a[6])?);
    Ok(p)
}
fn valid(a: &str) -> bool {
    a.strip_prefix("qtmc1").is_some_and(|s| {
        s.len() == 40
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(65)
        .collect()
}
fn colors() -> bool {
    if !io::stdout().is_terminal() || std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::*;
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        GetConsoleMode(h, &mut mode) != 0
            && SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
    #[cfg(not(windows))]
    {
        true
    }
}
struct Stats {
    start: Instant,
    last: Instant,
    work: u64,
    good: u64,
    bad: u64,
    credited: f64,
    ms: u128,
    block: u64,
    jobs: u64,
    history: VecDeque<(Instant, u64)>,
    events: VecDeque<String>,
    ansi: bool,
    worker: String,
    idx: usize,
    diff: f64,
    chart: VecDeque<f64>,
    endpoint: String,
    print_every: Duration,
    last_print: Instant,
    fee_recipient: Option<&'static str>,
    donation: bool,
    bus: Option<u32>,
    sensors: dashboard::Sensors,
    coin: &'static str,
    kind: &'static str,
    unit: (f64, &'static str),
    diff_text: String,
}
impl Stats {
    fn new(
        name: &str,
        worker: &str,
        idx: usize,
        pool: &pool::Pool,
        coin: &pool::Coin,
        address: &str,
    ) -> Self {
        let t = Instant::now();
        Self {
            start: t,
            last: t,
            work: 0,
            good: 0,
            bad: 0,
            credited: 0.,
            ms: 0,
            block: 0,
            jobs: 0,
            history: VecDeque::from([(t, 0)]),
            events: VecDeque::new(),
            ansi: colors(),
            worker: worker.to_string(),
            idx,
            diff: 0.,
            chart: VecDeque::new(),
            endpoint: pool.label(),
            print_every: Duration::from_secs(10),
            last_print: t,
            fee_recipient: pool.fee_recipient(coin, address),
            donation: false,
            bus: None,
            sensors: dashboard::sensors(name),
            coin: coin.name,
            kind: if coin.cpu() { "CPU" } else { "GPU" },
            unit: if coin.cpu() { (1e3, "kH/s") } else { (1e6, "MH/s") },
            diff_text: "--".into(),
        }
    }
    fn fee_label(&self) -> &'static str {
        if self.fee_recipient.is_some() {
            "1%"
        } else {
            "0%"
        }
    }
    fn event(&mut self, s: &str) {
        let line = format!(
            "{}   {}",
            dashboard::clock(self.start.elapsed().as_secs()),
            clean(s)
        );
        if !self.ansi {
            println!("{line}")
        }
        self.events.push_front(line);
        self.events.truncate(10);
    }
    fn show(&mut self, name: &str, waiting: usize, state: &str) {
        if self.last.elapsed() < Duration::from_secs(1) {
            return;
        }
        let t = Instant::now();
        self.last = t;
        self.history.push_back((t, self.work));
        if self.history.len() > 182 {
            self.history.pop_front();
        }
        let rate = |span: f64| {
            let (at, n) = self
                .history
                .iter()
                .min_by_key(|(i, _)| {
                    ((t.duration_since(*i).as_secs_f64() - span).abs() * 1000.) as u64
                })
                .unwrap();
            (self.work - *n) as f64 / t.duration_since(*at).as_secs_f64().max(0.001)
        };
        let hps = [rate(10.), rate(60.), rate(180.)];
        let rates = hps.map(|r| r / self.unit.0);
        #[cfg(target_os = "linux")]
        if let Some(dir) = std::env::var_os("QTMC_STATS_DIR") {
            let path = std::path::PathBuf::from(dir).join(format!("gpu-{}.json", self.idx));
            let tmp = path.with_extension("tmp");
            let data = json!({"idx":self.idx,"bus":self.bus,"mhs":hps[0]/1e6,"hps":hps[0],"kind":self.kind,"algo":self.coin.to_ascii_lowercase(),"up":self.start.elapsed().as_secs(),"good":self.good,"bad":self.bad});
            if let Err(e) =
                std::fs::write(&tmp, data.to_string()).and_then(|_| std::fs::rename(tmp, path))
            {
                eprintln!("Stats write failed: {e}");
            }
        }
        self.chart.push_back(rates[0]);
        if self.chart.len() > 90 {
            self.chart.pop_front();
        }
        if self.ansi {
            dashboard::draw(self, name, waiting, state, rates);
        } else if self.last_print.elapsed() >= self.print_every {
            self.last_print = t;
            println!(
                "{state}  {:.2} {}  Accepted {}  Rejected {}  Pending {}  RTT {} ms",
                rates[0], self.unit.1, self.good, self.bad, waiting, self.ms
            );
        }
    }
}
async fn send(
    w: &mut (impl AsyncWrite + Unpin),
    id: u64,
    method: &str,
    params: Value,
) -> Result<()> {
    write_message(
        w,
        json!({"id":id,"method":format!("mining.{method}"),"params":params}),
    )
    .await
}

const AGENT: &str = concat!("NonceFoundryMiner/", env!("CARGO_PKG_VERSION"));

async fn subscribe(w: &mut (impl AsyncWrite + Unpin)) -> Result<()> {
    write_message(w, json!({"id":1,"method":"mining.subscribe","params":[AGENT,"vardiff/1"],"extensions":[ranges::EXT]})).await
}

async fn answer_version(w: &mut (impl AsyncWrite + Unpin), msg: &Value) -> Result<bool> {
    if msg["method"] != "client.get_version" {
        return Ok(false);
    }
    // Server requests use a separate ID space from outgoing share submissions.
    let id = &msg["id"];
    if id.is_number() || id.is_string() {
        write_message(w, json!({"id":id,"result":AGENT,"error":null})).await?;
    }
    Ok(true)
}

async fn write_message(w: &mut (impl AsyncWrite + Unpin), value: Value) -> Result<()> {
    let mut msg = serde_json::to_vec(&value)?;
    msg.push(b'\n');
    timeout(WAIT, w.write_all(&msg)).await??;
    Ok(())
}
// A pool may send its initial target and job while authorizing the worker.
async fn handshake_reply(
    w: &mut (impl AsyncWrite + Unpin),
    lines: &mut (impl StreamExt<Item = Result<String, tokio_util::codec::LinesCodecError>> + Unpin),
    id: u64,
    deferred: &mut VecDeque<Value>,
) -> Result<Value> {
    timeout(WAIT, async {
        while let Some(line) = lines.next().await {
            let msg: Value = serde_json::from_str(&line?)?;
            if answer_version(w, &msg).await? {
                continue;
            }
            if msg["method"].is_null() && msg["id"].as_u64() == Some(id) {
                return Ok(msg);
            }
            if matches!(
                msg["method"].as_str(),
                Some("mining.set_target" | "mining.set_difficulty" | "mining.notify")
            ) {
                ensure!(
                    deferred.len() < 32,
                    "Too many pool messages before authorization"
                );
                deferred.push_back(msg);
            }
        }
        bail!("Pool disconnected during handshake")
    })
    .await
    .context("Pool handshake timed out")?
}

async fn session(
    g: &mut Gpu,
    worker: &str,
    stats: &mut Stats,
    stop: &AtomicBool,
    pool: &pool::Pool,
    budget: u64,
) -> Result<()> {
    let start = stats.work;
    let stream = pool.connect().await?;
    let (r, mut w) = tokio::io::split(stream);
    let mut lines = FramedRead::new(r, LinesCodec::new_with_max_length(16384));
    subscribe(&mut w).await?;
    let mut deferred = VecDeque::new();
    let sub = handshake_reply(&mut w, &mut lines, 1, &mut deferred).await?;
    let s = &sub["result"];
    ensure!(s[0] == "qtmc/1" && s[2] == 4, "invalid subscription");
    if stats.donation {
        ensure!(s[3] == "PPLNS", "Developer endpoint did not confirm PPLNS");
    }
    let mut ranges = ranges::Ranges::new(&sub)?;
    if ranges.enabled() {
        stats.event("Nonce prefetch enabled");
    }
    send(&mut w, 2, "authorize", json!([worker, "x"])).await?;
    let auth = handshake_reply(&mut w, &mut lines, 2, &mut deferred).await?;
    ensure!(
        auth["id"] == 2 && auth["result"] == true,
        "authorization failed: {}",
        clean(&auth["error"].to_string())
    );
    stats.event(&format!(
        "Authorized / {}",
        clean(s[3].as_str().unwrap_or("qtmc/1"))
    ));
    let mut target = None;
    let mut job = Value::Null;

    let mut weight = 0f64;
    let mut pending = HashMap::<u64, (Instant, f64)>::new();
    let mut seq = 2u64;
    let mut last_msg = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let remaining = budget - (stats.work - start);
        if remaining == 0 && pending.is_empty() {
            break;
        }
        if let Some(params) = ranges.prepare(remaining, &mut seq)? {
            send(&mut w, seq, "next_range", params).await?;
        }
        let ready = remaining > 0 && ranges.offset < RANGE && pending.len() < 64;
        stats.show(
            &g.name,
            pending.len(),
            if ready {
                "Mining"
            } else if pending.len() >= 64 || remaining == 0 {
                "Waiting for shares"
            } else {
                "Waiting for job"
            },
        );
        ensure!(
            last_msg.elapsed().as_secs() < if ranges.enabled() { 60 } else { 30 }
                && pending.values().all(|(at, _)| at.elapsed().as_secs() < 30),
            "pool timeout"
        );
        let message = if let Some(msg) = deferred.pop_front() {
            Some(msg)
        } else {
            let line = tokio::select! {
            biased;
            line=lines.next()=>Some(line),
            _=std::future::ready(()),if ready=>None,
            _=sleep(Duration::from_millis(100)),if !ready=>continue,
            };
            line.map(|line| -> Result<Value> {
                Ok(serde_json::from_str(&line.context("Pool disconnected")??)?)
            })
            .transpose()?
        };
        if let Some(msg) = message {
            if answer_version(&mut w, &msg).await? {
                continue;
            }
            last_msg = Instant::now();
            if ranges.receive(&msg)? {
                if !ranges.enabled() {
                    stats.event("Nonce prefetch unavailable");
                }
                continue;
            }
            let a = &msg["params"];
            match msg["method"].as_str() {
                Some("mining.set_target") => {
                    let t = word(&a[0])?;
                    ensure!(
                        t[..2] == [0, 0] && t[2] < 16 && t != [0; 32],
                        "invalid share difficulty"
                    );
                    target = Some(t)
                }
                Some("mining.notify") if *a != job => {
                    let t = target.context("missing target")?;
                    let p = header(a)?;
                    g.load(p, t)?;
                    weight = 2f64.powi(256) / (t.iter().fold(0., |v, b| v * 256. + *b as f64) + 1.);
                    ranges.reset(&a[0]);
                    job = a.clone();
                    stats.jobs += 1;
                    stats.diff = weight;
                    stats.diff_text = format!("{:.2}G", weight / 1e9);
                    let height = a[2].as_u64().unwrap();
                    if stats.block != height {
                        stats.event(&format!(
                            "NEW JOB    block {height}   diff {:.2}G",
                            weight / 1e9
                        ));
                    }
                    stats.block = height;
                }
                _ => {
                    if let Some((at, value)) = msg["id"].as_u64().and_then(|id| pending.remove(&id))
                    {
                        stats.ms = at.elapsed().as_millis();
                        if stats.donation {
                            stats.event(if msg["result"] == true {
                                "DEV ACCEPT"
                            } else {
                                "DEV REJECT"
                            });
                        } else if msg["result"] == true {
                            stats.good += 1;
                            stats.credited += value;
                            stats.event(&format!("ACCEPT #{}   {} ms", stats.good, stats.ms))
                        } else {
                            stats.bad += 1;
                            stats.event(&format!("REJECT {}", msg["error"]))
                        }
                    }
                }
            }
        } else {
            let size = g.batch.min(remaining.min(RANGE) as usize);
            let hits = g.scan(ranges.base + ranges.offset, size, false)?;
            ranges.offset += size as u64;
            stats.work += size as u64;
            for n in hits {
                seq += 1;
                send(
                    &mut w,
                    seq,
                    "submit",
                    json!([worker, ranges.submit_id, format!("{:08x}", n as u32)]),
                )
                .await?;
                pending.insert(seq, (Instant::now(), weight));
            }
            tokio::task::yield_now().await;
        }
    }
    Ok(())
}

/// Stratum V1 session for Yespower coins on CPU threads.
async fn cpu_session(
    m: &cpu::Miner,
    worker: &str,
    stats: &mut Stats,
    stop: &AtomicBool,
    pool: &pool::Pool,
    budget: u64,
    generation: &mut u64,
) -> Result<()> {
    let start = stats.work;
    let mut counted = m.hashes.load(Ordering::Relaxed);
    // Threads idle until this session publishes work. Clear it again on every exit path.
    struct Idle<'a>(&'a cpu::Miner);
    impl Drop for Idle<'_> {
        fn drop(&mut self) {
            self.0.set(None)
        }
    }
    let _idle = Idle(m);
    while m.shares.try_recv().is_ok() {}
    let stream = pool.connect().await?;
    let (r, mut w) = tokio::io::split(stream);
    let mut lines = FramedRead::new(r, LinesCodec::new_with_max_length(65536));
    write_message(&mut w, json!({"id":1,"method":"mining.subscribe","params":[AGENT]})).await?;
    let mut deferred = VecDeque::new();
    let sub = handshake_reply(&mut w, &mut lines, 1, &mut deferred).await?;
    let s = &sub["result"];
    let extranonce1 = hex::decode(s[1].as_str().context("missing extranonce1")?)?;
    let size = s[2].as_u64().context("missing extranonce2 size")? as usize;
    ensure!(
        extranonce1.len() <= 16 && (1..=8).contains(&size),
        "invalid subscription"
    );
    send(&mut w, 2, "authorize", json!([worker, "x"])).await?;
    let auth = handshake_reply(&mut w, &mut lines, 2, &mut deferred).await?;
    ensure!(
        auth["result"] == true,
        "authorization failed: {}",
        clean(&auth["error"].to_string())
    );
    stats.event(&format!("Authorized / {}", clean(&pool.label())));
    let mut difficulty: Option<f64> = None;
    let mut job: Option<cpu::Job> = None;
    let mut pending = HashMap::<u64, (Instant, f64)>::new();
    let mut seq = 2u64;
    let mut last_msg = Instant::now();
    let mut weight = 0f64;
    let publish = |job: &cpu::Job, d: f64, generation: &mut u64| -> Result<f64> {
        let target = cpu::target(d)?;
        *generation += 1;
        m.set(Some(Arc::new(cpu::Work {
            generation: *generation,
            job: job.clone(),
            extranonce1: extranonce1.clone(),
            extranonce2_size: size,
            target,
        })));
        Ok(2f64.powi(256) / (target.iter().rev().fold(0., |v, b| v * 256. + *b as f64) + 1.))
    };
    while !stop.load(Ordering::Relaxed) {
        let now = m.hashes.load(Ordering::Relaxed);
        stats.work += now - counted;
        counted = now;
        let used = stats.work - start;
        if used >= budget {
            m.set(None);
            if pending.is_empty() {
                break;
            }
        }
        while let Ok(share) = m.shares.try_recv() {
            if share.generation != *generation || used >= budget {
                continue;
            }
            seq += 1;
            send(
                &mut w,
                seq,
                "submit",
                json!([worker, share.job, share.extranonce2, share.ntime, format!("{:08x}", share.nonce)]),
            )
            .await?;
            pending.insert(seq, (Instant::now(), weight));
        }
        let mining = job.is_some() && difficulty.is_some() && used < budget;
        stats.show(
            "CPU",
            pending.len(),
            if mining { "Mining" } else if used >= budget { "Waiting for shares" } else { "Waiting for job" },
        );
        ensure!(
            last_msg.elapsed().as_secs() < 120 && pending.values().all(|(at, _)| at.elapsed().as_secs() < 30),
            "pool timeout"
        );
        let message = if let Some(msg) = deferred.pop_front() {
            Some(msg)
        } else {
            tokio::select! {
                line = lines.next() => Some(serde_json::from_str::<Value>(&line.context("Pool disconnected")??)?),
                _ = sleep(Duration::from_millis(100)) => None,
            }
        };
        let Some(msg) = message else { continue };
        if answer_version(&mut w, &msg).await? {
            continue;
        }
        last_msg = Instant::now();
        let a = &msg["params"];
        match msg["method"].as_str() {
            Some("mining.set_difficulty") => {
                let d = a[0].as_f64().context("difficulty")?;
                cpu::target(d)?;
                difficulty = Some(d);
                stats.diff_text = format!("{d:.4}");
                if let Some(j) = &job {
                    weight = publish(j, d, generation)?;
                }
            }
            Some("mining.notify") => {
                let j = cpu::Job::parse(a)?;
                let height = j.height.unwrap_or(0);
                if stats.block != height || job.is_none() {
                    stats.event(&format!("NEW JOB    block {height}   diff {}", stats.diff_text));
                }
                stats.block = height;
                stats.jobs += 1;
                if let Some(d) = difficulty {
                    weight = publish(&j, d, generation)?;
                }
                job = Some(j);
            }
            _ => {
                if let Some((at, value)) = msg["id"].as_u64().and_then(|id| pending.remove(&id)) {
                    stats.ms = at.elapsed().as_millis();
                    if stats.donation {
                        stats.event(if msg["result"] == true { "DEV ACCEPT" } else { "DEV REJECT" });
                    } else if msg["result"] == true {
                        stats.good += 1;
                        stats.credited += value;
                        stats.event(&format!("ACCEPT #{}   {} ms", stats.good, stats.ms))
                    } else {
                        stats.bad += 1;
                        stats.event(&format!("REJECT {}", msg["error"]))
                    }
                }
            }
        }
    }
    Ok(())
}

enum Engine {
    Gpu(Gpu),
    Cpu(cpu::Miner, u64),
}

fn coin_by_name(name: &str) -> Option<pool::Coin> {
    pool::COINS
        .iter()
        .find(|c| c.symbol.eq_ignore_ascii_case(name))
        .map(|c| **c)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let mut algo = "qtmc".to_owned();
    let mut endpoint = None;
    let mut args = std::env::args().skip(1);
    let mut addr = String::new();
    let mut worker = None;
    let mut idx = 0usize;
    let mut threads = None;
    let (mut n, mut r, mut key) = (None, None, None::<String>);
    let mut test = false;
    let mut list = false;
    let mut tune = true;
    let mut portable = false;
    let mut preview = false;
    let mut bench = 0u64;
    let mut seconds = 0;
    let mut print_time = 10u64;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--version" | "-V" => {
                println!(
                    "NonceFoundry Miner v{} | qtmc (GPU), varv, bi3, yespower (CPU) | dev fee {}",
                    env!("CARGO_PKG_VERSION"),
                    pool::FEE_POLICY
                );
                return Ok(());
            }
            "--algo" | "-a" => algo = args.next().context("algorithm")?.to_ascii_lowercase(),
            "--pool" | "--url" | "-o" => endpoint = Some(args.next().context("pool")?),
            "--address" => addr = args.next().context("address")?,
            "--worker" => worker = Some(args.next().context("worker")?),
            "--device" => idx = args.next().context("index")?.parse()?,
            "--threads" | "-t" => threads = Some(args.next().context("threads")?.parse()?),
            "--param-n" | "-N" => n = Some(args.next().context("N")?.parse()?),
            "--param-r" | "-R" => r = Some(args.next().context("r")?.parse()?),
            "--param-key" | "-K" => key = Some(args.next().context("key")?),
            "--bench" => bench = args.next().context("duration")?.parse()?,
            "--print-time" => {
                print_time = args.next().context("Print interval in seconds")?.parse()?;
                ensure!(
                    (1..=3600).contains(&print_time),
                    "Print interval must be 1 to 3600 seconds"
                );
            }
            "--seconds" => seconds = args.next().context("duration")?.parse()?,
            "--no-tune" => tune = false,
            "--portable" => portable = true,
            "--test" => test = true,
            "--list" => list = true,
            "--preview" => preview = true,
            "--help" | "-h" => {
                println!("NonceFoundry Miner\n\
                    noncefoundryminer -a ALGO --address ADDRESS [--worker NAME] [-o HOST:PORT] [options]\n\n\
                    Algorithms\n  qtmc      QTMC on AMD / NVIDIA GPU (OpenCL), qtmc/1, TLS by default\n  \
                    varv      VARV Yespower on CPU, Stratum V1\n  bi3       BI3 Yespower on CPU, Stratum V1\n  \
                    yespower  Custom Yespower 1.0 on CPU: --param-n N --param-r R [--param-key KEY] -o HOST:PORT\n\n\
                    GPU  --device INDEX --list --no-tune --portable\n\
                    CPU  --threads N (default: as many as fit in the L3 cache)\n\
                    All  --test --bench SECONDS --print-time SECONDS --seconds LIMIT --preview\n\
                    Pools: stratum+ssl:// or stratum+tcp://. Without a scheme QTMC uses TLS and Yespower uses TCP.\n\
                    Dev fee {}", pool::FEE_POLICY);
                return Ok(());
            }
            _ => bail!("Unknown option {a}"),
        }
    }
    let coin = if algo == "yespower" {
        let key: &'static str = Box::leak(key.unwrap_or_default().into_boxed_str());
        let params = cpu::Params {
            n: n.context("yespower needs --param-n")?,
            r: r.context("yespower needs --param-r")?,
            key,
        };
        params.validate()?;
        ensure!(endpoint.is_some(), "yespower needs a pool: -o HOST:PORT");
        pool::custom_yespower(params)
    } else {
        ensure!(
            n.is_none() && r.is_none() && key.is_none(),
            "--param-* options apply to -a yespower only"
        );
        coin_by_name(&algo).context("Supported algorithms: qtmc, varv, bi3, yespower")?
    };
    let worker = worker.unwrap_or_else(|| if coin.cpu() { "cpu" } else { "gpu" }.to_owned());
    let pool = pool::Pool::parse_with(
        endpoint.as_deref().unwrap_or(coin.default_pool),
        !coin.cpu(),
    )?;
    if preview {
        let mut stats = Stats::new("Preview", "rig01", 0, &pool, &coin, &addr);
        stats.start = Instant::now() - Duration::from_secs(60);
        stats.good = 5;
        stats.ms = 20;
        stats.jobs = 30;
        stats.block = 12345;
        let rate = if coin.cpu() { 4_200. } else { 210e6 };
        stats.work = (rate * 60.) as u64;
        stats.credited = rate * 61.;
        stats.diff_text = if coin.cpu() { "0.0625".into() } else { "2.15G".into() };
        let scale = stats.unit.0;
        stats.chart = VecDeque::from([0.6, 0.75, 0.95, 1.0, 0.97, 0.9, 1.0, 1.01, 1.0].map(|x| x * rate / scale));
        stats.ansi = true;
        stats.event("PREVIEW    Example data / offline");
        let r = rate / stats.unit.0;
        println!("{}", dashboard::frame(&stats, if coin.cpu() { "Example CPU" } else { "Example GPU" }, 0, "Preview", [r, r, r], 90, 24));
        return Ok(());
    }
    let built = match coin.algo {
        pool::Algo::Qtmc => {
            let devices = gpu::devices().context("Check your OpenCL loader and AMD or NVIDIA driver")?;
            for (i, d) in devices.iter().enumerate() {
                println!("[{i}] {}", d.name()?)
            }
            if list {
                return Ok(());
            }
            let device = devices
                .get(idx)
                .context("No matching AMD or NVIDIA GPU. Check the OpenCL driver and --device index.")?;
            if !test && bench == 0 {
                check_login(&coin, &mut addr, &worker)?;
            }
            let g = Gpu::select(device, portable, tune)?;
            if test {
                return Ok(());
            }
            let mut g = g;
            let bus = match device.vendor_id()? {
                0x10de => device.pci_bus_id_nv().ok(),
                0x1002 => device.pci_bus_id_amd().ok(),
                _ => None,
            };
            if bench > 0 {
                let stop = Arc::new(AtomicBool::new(false));
                let flag = stop.clone();
                ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;
                let start = Instant::now();
                let mut n = 0u64;
                while start.elapsed().as_secs() < bench && !stop.load(Ordering::Relaxed) {
                    g.scan(n & 0xffffffff, g.batch, false)?;
                    n += g.batch as u64;
                }
                println!("Benchmark {:.3} MH/s", n as f64 / start.elapsed().as_secs_f64() / 1e6);
                return Ok(());
            }
            (Engine::Gpu(g), bus)
        }
        pool::Algo::Yespower(params) => {
            let threads = threads.unwrap_or_else(|| cpu::auto_threads(&params));
            println!("[cpu] {} logical CPUs · {} threads · Yespower 1.0 {}", cpu::default_threads(), threads, params.label());
            if list {
                return Ok(());
            }
            let mut h = cpu::Hasher::new()?;
            let header: [u8; 80] = std::array::from_fn(|i| i as u8);
            let digest = hex::encode(h.hash(&params, &header)?);
            let expected = match coin.symbol {
                "varv" => Some("757a410daff6f040692bdb64ff06bf6f00b95de24b9616f66e70ef6c7087e1e3"),
                "bi3" => Some("0a4d406fce572a075a0425fab49e993b3bcdcf2bf68af6a7c93986ab192b4a31"),
                _ => None,
            };
            ensure!(expected.is_none_or(|e| e == digest), "Yespower self-test failed");
            println!("Self-test {} {}", coin.name, if expected.is_some() { "OK" } else { "hash computed" });
            if test {
                return Ok(());
            }
            if bench == 0 {
                check_login(&coin, &mut addr, &worker)?;
            }
            let miner = cpu::Miner::start(params, threads)?;
            if bench > 0 {
                let job = cpu::Job::parse(&json!(["bench", "00".repeat(32), "00", "00", [], "20000000", "1e00ffff", "00000000", true]))?;
                miner.set(Some(Arc::new(cpu::Work { generation: 1, job, extranonce1: vec![0; 4], extranonce2_size: 4, target: [0; 32] })));
                let start = Instant::now();
                sleep(Duration::from_secs(bench)).await;
                let n = miner.hashes.load(Ordering::Relaxed);
                println!("Benchmark {:.2} kH/s ({threads} threads)", n as f64 / start.elapsed().as_secs_f64() / 1e3);
                return Ok(());
            }
            (Engine::Cpu(miner, 0), None)
        }
    };
    let (mut engine, bus) = built;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;
    // Custom Yespower coins have no developer fee, so their fee endpoint is never used.
    let fee_pool = pool::Pool::parse_with(
        if coin.default_pool.is_empty() { pool::QTMC.default_pool } else { coin.default_pool },
        !coin.cpu(),
    )?;
    let mut cycle = pool::Cycle::new(coin.unit);
    let device_name = match &engine {
        Engine::Gpu(g) => g.name.clone(),
        Engine::Cpu(m, _) => format!("{} CPU threads", m.threads()),
    };
    let mut stats = Stats::new(&device_name, &worker, idx, &pool, &coin, &addr);
    let dev = stats.fee_recipient.map(|address| format!("{address}.dev"));
    println!("{} | Pool {} | Dev fee {}", coin.name, stats.endpoint, stats.fee_label());
    if dev.is_some() {
        println!("Developer work: {} (PPLNS)", fee_pool.label());
    }
    stats.bus = bus;
    stats.print_every = Duration::from_secs(print_time);
    if stats.ansi {
        print!("\x1b[2J\x1b[H");
    }
    let user = format!("{addr}.{worker}");
    if seconds > 0 {
        let flag = stop.clone();
        tokio::spawn(async move {
            sleep(Duration::from_secs(seconds)).await;
            flag.store(true, Ordering::Relaxed);
        });
    }
    while !stop.load(Ordering::Relaxed) {
        let before = stats.work;
        stats.donation = cycle.donation;
        let endpoint = cycle.endpoint(&pool, &fee_pool);
        stats.endpoint = endpoint.label();
        let (account, budget) = if let Some(dev) = &dev {
            (
                if cycle.donation { dev } else { &user },
                cycle.limit() - cycle.done,
            )
        } else {
            (&user, u64::MAX)
        };
        stats.event(if cycle.donation {
            "Dev fee 1% / NonceFoundry PPLNS / connecting"
        } else {
            "User / connecting"
        });
        let run = async {
            match &mut engine {
                Engine::Gpu(g) => session(g, account, &mut stats, &stop, endpoint, budget).await,
                Engine::Cpu(m, generation) => cpu_session(m, account, &mut stats, &stop, endpoint, budget, generation).await,
            }
        };
        let result = if cycle.donation {
            timeout(Duration::from_secs(180), run)
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("fee timeout")))
        } else {
            run.await
        };
        if dev.is_some() {
            cycle.advance(stats.work - before, result.is_err());
        }
        if let Err(e) = result {
            if stats.donation {
                stats.event("Fee unavailable / returning to user");
                continue;
            }
            stats.event(&format!("Retry in 10 s: {e}"));
            for _ in 0..100 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                stats.show(&device_name, 0, "Reconnecting");
                sleep(Duration::from_millis(100)).await;
            }
        }
    }
    println!("\nStopped. Accepted {}  Rejected {}", stats.good, stats.bad);
    Ok(())
}

fn check_login(coin: &pool::Coin, addr: &mut String, worker: &str) -> Result<()> {
    if addr.is_empty() {
        print!("Public {} payout address > ", coin.name);
        io::stdout().flush()?;
        io::stdin().read_line(addr)?;
        *addr = addr.trim().to_owned();
    }
    ensure!(coin.valid_address(addr), "Invalid {} address", coin.name);
    ensure!(
        (1..=32).contains(&worker.len())
            && worker
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "Invalid worker"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn block_one() {
        let v = include_str!("vector.txt")
            .split_whitespace()
            .collect::<Vec<_>>();
        let mut raw = hex::decode(v[0]).unwrap();
        raw.reverse();
        let a = json!([
            "work",
            1,
            1,
            hex::encode(&raw[23..55]),
            hex::encode(&raw[55..87]),
            1797109352,
            hex::encode(&raw[95..]),
            true
        ]);
        let h = header(&a).unwrap();
        assert_eq!(hex::encode(gpu::hash(&h, 5108908)), v[2]);
    }
    #[test]
    fn addresses() {
        assert!(valid(&format!("qtmc1{}", "a".repeat(40))));
        assert!(!valid("qtmc1"));
        assert!(!valid(&"a".repeat(45)));
    }
}

#[cfg(test)]
mod handshake_tests {
    use super::*;
    use futures_util::stream;

    #[tokio::test]
    #[ignore = "requires an OpenCL GPU"]
    async fn dev_session_refuses_unconfirmed_pplns_before_authorize() -> Result<()> {
        let devices = gpu::devices()?;
        let mut gpu = Gpu::select(devices.first().context("No GPU")?, false, false)?;
        for mode in [json!("SOLO"), Value::Null] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let endpoint = pool::Pool::parse(&format!("stratum+tcp://{}", listener.local_addr()?))?;
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let (r, mut w) = socket.split();
                let mut lines = FramedRead::new(r, LinesCodec::new());
                let sub: Value =
                    serde_json::from_str(&lines.next().await.unwrap().unwrap()).unwrap();
                assert_eq!(sub["method"], "mining.subscribe");
                write_message(
                    &mut w,
                    json!({"id":1,"result":["qtmc/1","00000000",4,mode]}),
                )
                .await
                .unwrap();
                assert!(lines.next().await.is_none());
            });
            let mut stats = Stats::new("Test", "rig", 0, &endpoint, &pool::QTMC, "user");
            stats.donation = true;
            let stop = AtomicBool::new(false);
            let result = timeout(
                WAIT,
                session(&mut gpu, "dev", &mut stats, &stop, &endpoint, pool::UNIT),
            )
            .await?;
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("did not confirm PPLNS"));
            assert_eq!(stats.work, 0);
            timeout(WAIT, server).await??;
        }
        Ok(())
    }

    #[tokio::test]
    async fn identifies_miner_on_subscribe_and_version_request() -> Result<()> {
        let mut w = Vec::new();
        subscribe(&mut w).await?;
        assert!(answer_version(&mut w, &json!({"method":"client.get_version","id":"v1"})).await?);
        assert!(answer_version(&mut w, &json!({"method":"client.get_version","id":null})).await?);
        assert!(!answer_version(&mut w, &json!({"id":3,"result":true})).await?);
        let agent = format!("NonceFoundryMiner/{}", env!("CARGO_PKG_VERSION"));
        let lines = String::from_utf8(w)?;
        let messages: Vec<Value> = lines
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        assert_eq!(
            messages,
            vec![
                json!({"id":1,"method":"mining.subscribe","params":[agent,"vardiff/1"],"extensions":[ranges::EXT]}),
                json!({"id":"v1","result":agent,"error":null}),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn keeps_notifications_in_order_during_handshake() {
        let mut w = Vec::new();
        let messages = [
            r#"{"id":1,"method":"client.get_version","params":[]}"#,
            r#"{"method":"mining.set_target"}"#,
            r#"{"id":1,"result":["qtmc/1","00000000",4]}"#,
            r#"{"method":"mining.notify"}"#,
            r#"{"id":2,"result":true}"#,
        ];
        let mut lines = stream::iter(messages.map(|msg| Ok(msg.to_owned())));
        let mut deferred = VecDeque::new();
        assert_eq!(
            handshake_reply(&mut w, &mut lines, 1, &mut deferred)
                .await
                .unwrap()["result"][0],
            "qtmc/1"
        );
        assert_eq!(
            handshake_reply(&mut w, &mut lines, 2, &mut deferred)
                .await
                .unwrap()["result"],
            true
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&w).unwrap(),
            json!({"id":1,"result":AGENT,"error":null})
        );
        let methods: Vec<_> = deferred
            .iter()
            .map(|m| m["method"].as_str().unwrap())
            .collect();
        assert_eq!(methods, ["mining.set_target", "mining.notify"]);
    }
}
