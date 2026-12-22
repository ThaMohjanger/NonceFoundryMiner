# NonceFoundry Miner v1

**QTMC** · AMD & NVIDIA OpenCL · Windows x64 / Linux x86_64 · **1% dev fee**

[Windows ZIP](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.0.0/NonceFoundryMiner-1.0.0-windows-x64.zip) · [HiveOS package](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.0.0/noncefoundryminer-1.0.0.tar.gz) · [Release and checksums](https://github.com/ThaMohjanger/NonceFoundryMiner/releases/tag/v1.0.0)

## Windows

1. Install the GPU driver with OpenCL support. Extract the ZIP.
2. Run **noncefoundryminer.exe** and enter your public QTMC address.
3. Look for **ACCEPT**. Press Ctrl+C to stop.

Default pool: noncefoundry.online:3443 (TLS). Use a public address only. The Windows executable is unsigned.

~~~powershell
.\noncefoundryminer.exe --list
.\noncefoundryminer.exe --test
.\noncefoundryminer.exe --bench 30
.\noncefoundryminer.exe -a qtmc --pool noncefoundry.online:3443 --address YOUR_QTMC_ADDRESS --worker rig01 --device 0
~~~

## HiveOS custom miner

1. Add your public QTMC wallet. Create a Flight Sheet for QTMC and select that wallet.
2. Set **Pool** to **Configure in miner** and **Miner** to **Custom**. Open **Setup Miner Config**.
3. Paste this direct link into **Installation URL**.

~~~text
https://github.com/ThaMohjanger/NonceFoundryMiner/releases/download/v1.0.0/noncefoundryminer-1.0.0.tar.gz
~~~

| Field | Value |
| --- | --- |
| Miner name | `noncefoundryminer` |
| Hash algorithm | `qtmc` if available. The binary defaults to QTMC. |
| Wallet and worker template | `%WAL%.%WORKER_NAME%` |
| Pool URL | `noncefoundry.online:3443` |
| Pass | `x` |
| Extra config arguments | Leave blank for all GPUs |

4. Save the Flight Sheet and apply it to the rig. Each GPU gets a worker suffix such as `_0`. Check the miner log for **ACCEPT**.

Use `devices=0,2` to limit mining to OpenCL indices 0 and 2. Add `--no-tune` for faster startup or `--portable` for generic OpenCL. Example: `devices=0,2 --no-tune`.

HiveOS integration is experimental. The scripts were tested with simulated devices. Physical HiveOS rigs are unverified. Requires glibc 2.31+, jq and AMD or NVIDIA OpenCL drivers.

## Linux and troubleshooting

Extract the HiveOS archive on Linux and run `./noncefoundryminer/noncefoundryminer --list`. CLI options match Windows. Use one process per GPU outside HiveOS.

- No platforms or devices: check the vendor OpenCL driver and the OpenCL ICD loader.
- No accepted shares: check your wallet, pool and worker. Use a qtmc/1 pool with a 32-bit prefix, mining.set_target and mining.notify. TLS is the default. Use stratum+tcp://host:port only for unencrypted connections.
- NVIDIA tuning runs at startup. Use `--preview` for an offline dashboard example.
- The miner allocates 1% of hashes per completed cycle to the developer on the selected pool. User work runs first. Pool fees are separate.

## Build

Rust stable with Visual Studio C++ Build Tools on Windows or gcc, make and perl on Linux.

~~~sh
cargo test --locked
cargo build --release --locked
~~~

Fee-free build: `cargo build --release --locked --no-default-features`. Package the Linux build with `bash hive/package.sh`.

[Apache 2.0](LICENSE)
