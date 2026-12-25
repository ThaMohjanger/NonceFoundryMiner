#!/usr/bin/env bash
nfm_config() {
    local login="$CUSTOM_TEMPLATE" pool="${CUSTOM_URL:-}" algo=qtmc threads=""
    local wallet="${login%%.*}" rig="${WORKER_NAME:-rig}" list=all opt tmp pattern
    local -a args=() opts=()
    [[ $login != *.* ]] || rig="${login#*.}"
    read -ra opts <<< "${CUSTOM_USER_CONFIG//$'\n'/ }"
    for opt in "${opts[@]}"; do
        case "$opt" in
            algo=*) algo=${opt#algo=} ;;
            devices=*) list=${opt#devices=} ;;
            threads=*) threads=${opt#threads=} ;;
            --portable|--no-tune) args+=("$opt") ;;
            *) echo "Unsupported setting: $opt" >&2; return 1 ;;
        esac
    done
    case "$algo" in
        qtmc) pattern='^qtmc1[0-9a-f]{40}$'; pool=${pool:-noncefoundry.online:3443} ;;
        varv) pattern='^big1q[02-9ac-hj-np-z]{38}([02-9ac-hj-np-z]{20})?$'; pool=${pool:-stratum+tcp://noncefoundry.online:19421} ;;
        bi3) pattern='^bi31q[02-9ac-hj-np-z]{38}([02-9ac-hj-np-z]{20})?$'; pool=${pool:-stratum+tcp://noncefoundry.online:19431} ;;
        *) echo "Unsupported algo=$algo. Use qtmc, varv or bi3." >&2; return 1 ;;
    esac
    [[ $wallet =~ $pattern ]] || { echo "Expected %WAL%.%WORKER_NAME% with a ${algo^^} address" >&2; return 1; }
    rig=${rig//[^a-zA-Z0-9_-]/_}
    [[ $pool =~ ^(stratum\+(ssl|tls|tcp)://)?[a-zA-Z0-9.-]+:[0-9]{1,5}$ ]] || { echo "Expected one pool host:port" >&2; return 1; }
    args=(-a "$algo" "${args[@]}")
    if [[ $algo == qtmc ]]; then
        [[ -z $threads ]] || { echo "threads= applies to varv and bi3" >&2; return 1; }
        [[ $list == all || $list =~ ^[0-9]+(,[0-9]+)*$ ]] || return 1
    else
        [[ $list == all ]] || { echo "devices= applies to qtmc only" >&2; return 1; }
        list=cpu
        if [[ -n $threads ]]; then
            [[ $threads =~ ^[1-9][0-9]{0,2}$ ]] || { echo "threads= must be 1 to 256" >&2; return 1; }
            args+=(--threads "$threads")
        fi
    fi
    tmp=$(mktemp "$CUSTOM_CONFIG_FILENAME.XXXXXX") || return 1
    printf '%s\n' "$wallet" "${rig:0:24}" "$pool" "$list" "${args[@]}" >"$tmp" && mv -f "$tmp" "$CUSTOM_CONFIG_FILENAME"
}
nfm_config || return 1
