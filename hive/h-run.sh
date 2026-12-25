#!/usr/bin/env bash
set -eo pipefail
cd "$(dirname "$0")"
source ./h-manifest.conf
mapfile -t cfg < "$CUSTOM_CONFIG_FILENAME"
[[ ${#cfg[@]} -ge 4 ]]
mkdir -p "$(dirname "$CUSTOM_LOG_BASENAME")"
export NO_COLOR=1 QTMC_STATS_DIR=/run/noncefoundryminer-hive
mkdir -p "$QTMC_STATS_DIR"
exec 9>"$QTMC_STATS_DIR/lock"
flock -n 9 || { echo 'NonceFoundry Miner already running'; exit 1; }
rm -f "$QTMC_STATS_DIR"/gpu-*.json
pids=()
stop_all(){
    if (( ${#pids[@]} )); then kill -TERM "${pids[@]}" 2>/dev/null || true; wait || true; fi
}
trap stop_all EXIT
trap 'exit 0' TERM INT HUP
if [[ ${cfg[3]} == cpu ]]; then
    # Yespower coins: one CPU process for all threads.
    ./noncefoundryminer --address "${cfg[0]}" --worker "${cfg[1]}" --pool "${cfg[2]}" "${cfg[@]:4}" \
        > >(sed -u "s/^/[CPU] /" | tee -a "$CUSTOM_LOG_BASENAME.log") 2>&1 &
    pids+=("$!")
    wait -n
    exit 1
fi
devices=$(./noncefoundryminer --list)
echo "$devices"
mapfile -t ids < <(sed -nE 's/^\[([0-9]+)\].*/\1/p' <<< "$devices")
[[ ${#ids[@]} -gt 0 ]] || { echo 'No OpenCL GPUs'; exit 1; }
if [[ ${cfg[3]} != all ]]; then IFS=, read -ra ids <<< "${cfg[3]}"; fi
seen=,
for id in "${ids[@]}"; do
    [[ $id =~ ^[0-9]+$ && $devices == *"[$id] "* && $seen != *",$id,"* ]] || { echo "Invalid or duplicate GPU $id"; exit 1; }
    seen+="$id,"
done
for id in "${ids[@]}"; do
    ./noncefoundryminer --address "${cfg[0]}" --worker "${cfg[1]}_$id" --pool "${cfg[2]}" --device "$id" "${cfg[@]:4}" \
        > >(sed -u "s/^/[GPU $id] /" | tee -a "$CUSTOM_LOG_BASENAME.log") 2>&1 &
    pids+=("$!")
done
wait -n
exit 1
