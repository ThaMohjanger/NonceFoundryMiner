#!/usr/bin/env bash
qtmc_stats() {
    local -a files
    local telemetry
    khs=0
    stats=null
    mapfile -t files < <(find /run/noncefoundryminer-hive -maxdepth 1 -name 'gpu-*.json' -mmin -0.5 2>/dev/null)
    (( ${#files[@]} )) || return 0
    telemetry=$(jq -c 'objects' <<< "$gpu_stats" 2>/dev/null) || telemetry=''
    [[ -n $telemetry ]] || telemetry='{}'
    if [[ -n ${gpu_detect_json:-} ]]; then
        local buses=() bus
        while read -r bus; do
            if [[ $bus =~ ^([[:xdigit:]]{4}:)?([[:xdigit:]]{2}): ]]; then
                buses+=("$((16#${BASH_REMATCH[2]}))")
            else
                buses+=(null)
            fi
        done < <(jq -r 'to_entries[] | select(.value) | .value.busid' <<< "$gpu_detect_json" 2>/dev/null)
        if (( ${#buses[@]} )); then
            telemetry=$(jq -c --argjson ids "$(printf '%s\n' "${buses[@]}" | jq -sc .)" '.bus_numbers=$ids' <<< "$telemetry")
        fi
    fi
    stats=$(jq -cs --argjson sys "$telemetry" '
      sort_by(.idx) |
      def sensor($key): [.[] | .bus as $bus |
        (if $bus==null then null else (($sys.bus_numbers // []) | index($bus)) end) as $pos |
        if $pos==null then null else $sys[$key][$pos] end];
      (.[0].kind=="CPU") as $cpu |
      {hs:(if $cpu then map((.hps//0)/1000) else map(.mhs) end),hs_units:(if $cpu then "khs" else "mhs" end),
       temp:(if $cpu then [] else sensor("temp") end),fan:(if $cpu then [] else sensor("fan") end),
       uptime:(map(.up)|min),ver:"1.3.0",algo:(.[0].algo//"qtmc"),ar:[(map(.good)|add),(map(.bad)|add)]}
       + (if ($cpu|not) and all(.[]; .bus!=null) then {bus_numbers:map(.bus)} else {} end)
    ' "${files[@]}") || { stats=null; return 0; }
    khs=$(jq -r 'if .hs_units=="khs" then .hs|add else .hs|add*1000 end' <<< "$stats")
}
qtmc_stats
