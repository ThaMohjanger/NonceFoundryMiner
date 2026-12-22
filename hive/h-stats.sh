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
      {hs:map(.mhs),hs_units:"mhs",temp:sensor("temp"),fan:sensor("fan"),
       uptime:(map(.up)|min),ver:"1.0.0",algo:"qtmc",ar:[(map(.good)|add),(map(.bad)|add)]}
       + (if all(.[]; .bus!=null) then {bus_numbers:map(.bus)} else {} end)
    ' "${files[@]}") || { stats=null; return 0; }
    khs=$(jq -r '.hs|add*1000' <<< "$stats")
}
qtmc_stats
