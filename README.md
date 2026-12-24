# NonceFoundry Miner v1.2.0

**QTMC** · AMD & NVIDIA OpenCL · Windows x64 / Linux x86_64 · **0% dev fee on NonceFoundry, 1% elsewhere**

[Windows ZIP](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.2.0/NonceFoundryMiner-1.2.0-windows-x64.zip) · [HiveOS package](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.2.0/noncefoundryminer-1.2.0.tar.gz) · [Release and checksums](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/tag/v1.2.0)

## Windows quick start

You can start the miner from Command Prompt (CMD) or PowerShell. Both run the same unsigned Windows executable. If you prefer to review and compile the code yourself, see [Build from source](#build-from-source).

### 1. Check the ZIP before extracting it

Download the Windows ZIP above. In File Explorer, open the folder containing the ZIP, type `cmd` in the address bar and press Enter. Run this command for **v1.2.0**.

~~~bat
certutil -hashfile NonceFoundryMiner-1.2.0-windows-x64.zip SHA256
~~~

Compare the result with the Windows ZIP entry in [SHA256SUMS.txt](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.2.0/SHA256SUMS.txt). Ignore letter case. If the values differ, stop. A match confirms the file matches the release checksum. It does not establish that the software is safe.

### 2. Choose a GPU

Install your AMD or NVIDIA driver with OpenCL support. Extract the ZIP, open the folder containing `noncefoundryminer.exe` and type `cmd` in the address bar again. List your GPUs and note the device number.

~~~bat
.\noncefoundryminer.exe --list
~~~

### 3. Start mining

Open [Getting Started](https://noncefoundry.online/qtmc/start#setup), choose PPLNS or SOLO, enter your **public** QTMC address and worker name, then select Windows and your GPU number. Choose **Copy command**, paste into CMD and press Enter. Never enter a private key or recovery phrase.

To edit a command by hand, replace `YOUR_QTMC_ADDRESS`, `rig01` and the device number below. Both ports use TLS by default.

**PPLNS · shared rewards · port 3443**

~~~bat
.\noncefoundryminer.exe -a qtmc --pool noncefoundry.online:3443 --address YOUR_QTMC_ADDRESS --worker rig01 --device 0
~~~

**SOLO · reward goes to the block finder after the pool fee · port 3444**

~~~bat
.\noncefoundryminer.exe -a qtmc --pool noncefoundry.online:3444 --address YOUR_QTMC_ADDRESS --worker rig01 --device 0
~~~

Look for **ACCEPT** in the terminal. Check your [miner dashboard](https://noncefoundry.online/qtmc/miner) using your public address. Press **Ctrl+C** to stop.

Optional checks before mining

~~~bat
.\noncefoundryminer.exe --test
.\noncefoundryminer.exe --bench 30
~~~

## HiveOS custom miner

1. Add your public QTMC wallet. Create a Flight Sheet for QTMC and select that wallet.
2. Set **Pool** to **Configure in miner** and **Miner** to **Custom**. Open **Setup Miner Config**.
3. Paste this direct link into **Installation URL**.

~~~text
https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.2.0/noncefoundryminer-1.2.0.tar.gz
~~~

| Field | Value |
| --- | --- |
| Miner name | `noncefoundryminer` |
| Hash algorithm | `qtmc` if available. The binary defaults to QTMC. |
| Wallet and worker template | `%WAL%.%WORKER_NAME%` |
| Pool URL | PPLNS `noncefoundry.online:3443` or SOLO `noncefoundry.online:3444` |
| Pass | `x` |
| Extra config arguments | Leave blank for all GPUs |

4. Save the Flight Sheet and apply it to the rig. Each GPU gets a worker suffix such as `_0`. Check the miner log for **ACCEPT**.

Use `devices=0,2` to limit mining to OpenCL indices 0 and 2. Add `--no-tune` for faster startup or `--portable` for generic OpenCL. Example: `devices=0,2 --no-tune`.

HiveOS integration is experimental. The scripts were tested with simulated devices. Physical HiveOS rigs are unverified. Requires glibc 2.31+, jq and AMD or NVIDIA OpenCL drivers.

## Linux and troubleshooting

Extract the HiveOS archive on Linux and run `./noncefoundryminer/noncefoundryminer --list`. CLI options match Windows. Use one process per GPU outside HiveOS.

- No platforms or devices: check the vendor OpenCL driver and the OpenCL ICD loader.
- No accepted shares: check your wallet, pool and worker. Use a qtmc/1 pool with a 32-bit prefix, mining.set_target and mining.notify. TLS is the default. Use stratum+tcp://host:port only for unencrypted connections.
- NVIDIA tuning compares kernels and work groups at startup. Compare `--bench 30 --no-tune` with `--bench 30` on the same GPU. Use `--preview` for an offline dashboard example.
- The miner skips developer work on `noncefoundry.online` and its subdomains, including PPLNS and SOLO. On other hosts, including IP addresses, 1% of hashes per completed cycle go to NonceFoundry PPLNS over TLS (noncefoundry.online:3443), even when you mine SOLO. Your own work stays on your selected pool. If the fee connection fails or does not confirm PPLNS, the miner returns to your pool. Pool fees are separate.

## Nonce prefetch

Compatible QTMC pools can assign more work on the same block template. At 75% of each range the miner requests one more prefix. A new job cancels queued work. Look for `Nonce prefetch enabled` at startup. Pools without the extension keep the standard qtmc/1 flow.

## Console

Use `-o HOST:PORT` to select a pool. Set `NO_COLOR=1` for line-based output. Use `--print-time SECONDS` to change the hash rate log interval from its default of 10 seconds.

## Build from source

Install Git and stable Rust. On Windows, install Visual Studio Build Tools with Desktop development with C++. On Linux, install gcc, make and perl. Clone the tagged release.

~~~sh
git clone --branch v1.2.0 --depth 1 https://github.com/ThaMohjanger/NonceFoundryMiner.git
cd NonceFoundryMiner
~~~

Review the code and dependencies before running Cargo. When ready, test and build.

~~~sh
cargo test --locked
cargo build --release --locked
~~~

On Windows, run `cd target\release` and use the same commands as above. On Linux, run `./target/release/noncefoundryminer --list` from the repository root and use that executable path in your launch command.

Build without the miner developer fee (pool fees still apply): `cargo build --release --locked --no-default-features`. Package the Linux build with `bash hive/package.sh`.

[Apache 2.0](LICENSE)
