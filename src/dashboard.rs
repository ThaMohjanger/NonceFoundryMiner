use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CYAN: &str = "96";
const GREEN: &str = "92";
const RED: &str = "91";
const GOLD: &str = "93";
const DIM: &str = "90";
const WHITE: &str = "97";

pub type Sensors = Arc<Mutex<Option<(Instant, String)>>>;
pub fn sensors(name: &str) -> Sensors {
    let data = Arc::new(Mutex::new(None));
    if !name.to_ascii_lowercase().contains("nvidia") {
        return data;
    }
    let name = name.to_owned();
    let dest = data.clone();
    std::thread::spawn(move || {
        #[cfg(windows)]
        let bin = std::path::Path::new(r"C:\Windows\System32\nvidia-smi.exe");
        #[cfg(not(windows))]
        let bin = std::path::Path::new("/usr/bin/nvidia-smi");
        loop {
            let mut cmd = std::process::Command::new(bin);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let Ok(out)=cmd.args(["--query-gpu=name,temperature.gpu,fan.speed,power.draw,clocks.sm,clocks.mem,utilization.gpu","--format=csv,noheader,nounits"]).output() else{return};
            if let Some(line) = parse(&String::from_utf8_lossy(&out.stdout), &name) {
                *dest.lock().unwrap() = Some((Instant::now(), line));
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    data
}
fn parse(s: &str, name: &str) -> Option<String> {
    let mut rows = s
        .lines()
        .map(|l| l.split(',').map(str::trim).collect::<Vec<_>>())
        .filter(|r| r.len() == 7 && r[0] == name);
    let r = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let val = |i: usize, u: &str| {
        r[i].parse::<f32>()
            .ok()
            .filter(|x| x.is_finite())
            .map(|x| format!("{x:.0}{u}"))
            .unwrap_or("--".into())
    };
    Some(format!(
        "Temp {}   Fan {}   Power {}   Core {}   Mem {}   Load {}",
        val(1, "C"),
        val(2, "%"),
        val(3, "W"),
        val(4, "MHz"),
        val(5, "MHz"),
        val(6, "%")
    ))
}
fn dimensions() -> (usize, usize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::*;
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        if GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) != 0 {
            let w = info.srWindow;
            return ((w.Right - w.Left) as usize, (w.Bottom - w.Top) as usize);
        }
    }
    (96, 24)
}
pub fn clock(t: u64) -> String {
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}
pub fn frame(
    s: &super::Stats,
    name: &str,
    waiting: usize,
    state: &str,
    rates: [f64; 3],
    w: usize,
    h: usize,
) -> String {
    let w = w.clamp(24, 112);
    let mut rows = Vec::new();
    let mut line = |tone: &str, text: String| {
        rows.push(format!(
            "\x1b[{tone}m{:<width$}\x1b[0m\x1b[K",
            text.chars().take(w).collect::<String>(),
            width = w
        ))
    };
    let uptime = clock(s.start.elapsed().as_secs());
    let elapsed = s.start.elapsed().as_secs_f64().max(0.001);
    let (scale, unit) = s.unit;
    let avg = s.work as f64 / elapsed / scale;
    let est = s.credited / elapsed / scale;
    let pct = if s.good + s.bad > 0 {
        format!("{:.1}%", 100. * s.good as f64 / (s.good + s.bad) as f64)
    } else {
        "--".into()
    };
    let rule = "─".repeat(w);
    let title = format!(
        "  NonceFoundry Miner v{}   /   {}",
        env!("CARGO_PKG_VERSION"),
        s.coin
    );
    line(
        "1;30;106",
        format!("{title:<len$}UP {uptime}  ", len = w.saturating_sub(13)),
    );
    line(
        if state == "Mining" { GREEN } else { GOLD },
        format!("  {state}   {}", s.endpoint),
    );
    line(
        if s.donation { GOLD } else { DIM },
        format!(
            "  {}   |   Dev fee {}{}",
            s.worker,
            s.fee_label(),
            if s.donation { " (active)" } else { "" },
        ),
    );
    line(DIM, rule.clone());
    if w >= 78 {
        line(
            CYAN,
            format!(
                "  {:<4}{:<25}{:>10}{:>10}{:>10}{:>11}",
                s.kind, "DEVICE", "10s", "60s", "3m", format!("AVG {unit}")
            ),
        );
        line(
            WHITE,
            format!(
                "  {:<4}{:<25}{:>10.2}{:>10.2}{:>10.2}{:>11.2}",
                s.idx,
                super::clean(name).chars().take(24).collect::<String>(),
                rates[0],
                rates[1],
                rates[2],
                avg
            ),
        );
    } else {
        line(WHITE, format!("  {} {}  {name}", s.kind, s.idx));
        line(CYAN, format!("  {:.2} {unit}    Avg {avg:.2} {unit}", rates[0]));
    }
    if let Some((_, ref text)) = s
        .sensors
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(16))
    {
        line(WHITE, format!("  {text}"))
    }
    let peak = s.chart.iter().copied().fold(0.01_f64, f64::max);
    let graph: String = s
        .chart
        .iter()
        .skip(s.chart.len().saturating_sub(w.saturating_sub(19)))
        .map(|x| {
            ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][((x / peak * 7.).round() as usize).min(7)]
        })
        .collect();
    line(GREEN, format!("  {:.2} {unit}   {graph}", rates[0]));
    line(DIM, rule.clone());
    line(
        if s.bad > 0 { GOLD } else { GREEN },
        format!(
            "  Accepted {}   Rejected {}   Pending {waiting}   Success {pct}",
            s.good, s.bad
        ),
    );
    line(
        WHITE,
        format!(
            "  Block {}   Jobs {}   RTT {} ms   Share diff {}",
            s.block, s.jobs, s.ms, s.diff_text
        ),
    );
    line(WHITE, format!("  Pool estimate (session) {est:.2} {unit}"));
    line(DIM, rule);
    line(CYAN, "  TIME       SESSION LOG".into());
    let limit = h.saturating_sub(rows.len() + 1).min(10);
    for event in s.events.iter().take(limit).rev() {
        let tone = if event.contains("ACCEPT") {
            GREEN
        } else if event.contains("REJECT") {
            RED
        } else if event.contains("Retry") {
            GOLD
        } else {
            WHITE
        };
        rows.push(format!(
            "\x1b[{tone}m  {}\x1b[0m\x1b[K",
            event.chars().take(w - 2).collect::<String>()
        ));
    }
    rows.push("\x1b[90m  Ctrl+C  Stop mining\x1b[0m\x1b[K".into());
    rows.truncate(h.max(1));
    rows.join("\r\n")
}
pub fn draw(s: &super::Stats, name: &str, waiting: usize, state: &str, rates: [f64; 3]) {
    let (w, h) = dimensions();
    let mut stdout = io::stdout().lock();
    let _ = write!(
        stdout,
        "\x1b[H{}\x1b[J",
        frame(s, name, waiting, state, rates, w, h)
    );
    let _ = stdout.flush();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_adapts_to_console_size() {
        let coin = &crate::pool::QTMC;
        let pool = crate::pool::Pool::parse(coin.default_pool).unwrap();
        let s = crate::Stats::new("Example", "rig", 0, &pool, coin, "user");
        for width in [48, 80, 110] {
            let frame = frame(&s, "Example", 0, "Mining", [1., 2., 3.], width, 20);
            assert!(frame.contains("Dev fee 0%"));
            assert!(frame.contains("Accepted 0"));
            assert!(frame.contains("Pool estimate (session)"));
            assert!(!frame.contains("Total "));
            assert!(frame.contains("Ctrl+C"));
            assert!(frame.lines().count() <= 20);
        }
    }

    #[test]
    fn sensors_are_device_specific() {
        let line = "NVIDIA GeForce GTX 1050, 62, 35, [N/A], 1733, 3504, 99";
        assert!(parse(line, "NVIDIA GeForce GTX 1050")
            .unwrap()
            .contains("Power --"));
        assert!(parse(&format!("{line}\n{line}"), "NVIDIA GeForce GTX 1050").is_none());
    }
}
