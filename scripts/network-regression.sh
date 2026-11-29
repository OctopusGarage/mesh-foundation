#!/bin/sh
# Run as root on Linux or inside an isolated Linux container.
set -eu

if [ "$#" -ne 2 ]; then
    printf 'Usage: %s ABSOLUTE_PEER_BINARY ABSOLUTE_REPORT_DIR\n' "$0" >&2
    exit 2
fi
peer=$1
report=$2
case "$peer:$report" in /*:/*) ;; *) exit 2 ;; esac
if [ ! -x "$peer" ] || [ "$(id -u)" != 0 ]; then
    printf 'An executable peer fixture and Linux network administration access are required.\n' >&2
    exit 2
fi
mkdir -p "$report"
if [ -e "$report/results.tsv" ]; then
    printf 'Use a fresh report directory for each run.\n' >&2
    exit 2
fi
state=$(mktemp -d)
client="mesh-client-$$"
router="mesh-router-$$"
server="mesh-server-$$"
server_pid=
client_pid=
namespaces=
cleanup() {
    if [ -n "$client_pid" ]; then
        kill "$client_pid" 2>/dev/null || true
        wait "$client_pid" 2>/dev/null || true
    fi
    if [ -n "$server_pid" ]; then
        kill "$server_pid" 2>/dev/null || true
        wait "$server_pid" 2>/dev/null || true
    fi
    for ns in $namespaces; do
        ip netns del "$ns" || true
    done
    rm -rf -- "$state"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

for ns in "$client" "$router" "$server"; do
    ip netns add "$ns"
    namespaces="$ns $namespaces"
    ip -n "$ns" link set lo up
done
ip link add ca netns "$client" type veth peer name rc netns "$router"
ip link add sa netns "$server" type veth peer name rs netns "$router"
ip -n "$client" addr add 10.231.1.2/24 dev ca
ip -n "$router" addr add 10.231.1.1/24 dev rc
ip -n "$router" addr add 10.231.2.1/24 dev rs
ip -n "$server" addr add 10.231.2.2/24 dev sa
ip -n "$client" link set ca up
ip -n "$server" link set sa up
ip -n "$router" link set rc up
ip -n "$router" link set rs up
ip -n "$client" route add 10.231.2.0/24 via 10.231.1.1
ip -n "$server" route add 10.231.1.0/24 via 10.231.2.1
ip netns exec "$router" sysctl -qw net.ipv4.ip_forward=1
ip -n "$client" route get 10.231.2.2 >"$report/route.txt"

printf 'scenario\tcommitted\trecords\tbytes\telapsed_ms\n' >"$report/results.tsv"
await_marker() {
    for _ in $(seq 1 100); do
        if grep -q "$3" "$2"; then return; fi
        if ! kill -0 "$1" 2>/dev/null; then break; fi
        sleep 0.1
    done
    cat "$2" >&2
    printf 'Fixture did not reach expected marker %s\n' "$3" >&2
    exit 1
}
start_server() {
    server_log="$report/$1-server.log"
    MESH_SDK_FIXTURE_BODY_GATE="$state/body-release" \
        timeout -k 2 65 ip netns exec "$server" "$peer" "${4:---serve-fixture}" "$2" "$3" >"$server_log" 2>&1 &
    server_pid=$!
    await_marker "$server_pid" "$server_log" '^READY '
}
fetch() {
    scenario=$1
    namespace=$2
    address=$3
    database=$4
    total=$5
    new=$6
    deadline=$7
    log="$report/$scenario-client.log"
    if ! timeout -k 2 "$deadline" ip netns exec "$namespace" "$peer" --fetch-fixture \
        "$address" "$database" "$total" "$new" >"$log" 2>&1; then
        cat "$log" >&2
        exit 1
    fi
    status=0
    wait "$server_pid" || status=$?
    server_pid=
    if [ "$status" -ne 0 ]; then
        cat "$server_log" >&2
        exit "$status"
    fi
    awk -v name="$scenario" '
        /^RESULT / {
            gsub(/[[:alpha:]_]+=/, "")
            printf "%s\t%s\t%s\t%s\t%s\n", name, $2, $3, $4, $5
            found++
        }
        END { if (found != 1) exit 1 }
    ' "$log" >>"$report/results.tsv"
}
round_trip() {
    start_server "$1" "$3" "$5"
    fetch "$@"
}

for run in 1 2 3; do
    round_trip "loopback-$run" "$server" 127.0.0.1:43121 "$state/loop-$run.sqlite" 64 64 10
done

address=10.231.2.2:43121
round_trip routed-initial "$client" "$address" "$state/routed.sqlite" 24 24 15
round_trip routed-reopen "$client" "$address" "$state/routed.sqlite" 24 0 15

for dev in rc rs; do
    ip netns exec "$router" tc qdisc add dev "$dev" root netem delay 25ms 8ms loss 1% rate 12mbit
done
round_trip weak-initial "$client" "$address" "$state/weak.sqlite" 24 24 45
round_trip weak-reopen "$client" "$address" "$state/weak.sqlite" 24 0 45

# Exercise the same gated response with its route intact before fault injection.
cp "$state/weak.sqlite" "$state/control.sqlite"
touch "$state/body-release"
start_server weak-release-control "$address" 32 --stall-fixture
fetch weak-release-control "$client" "$address" "$state/control.sqlite" 32 8 45
grep -q '^BODY_RELEASED$' "$server_log"
rm -- "$state/body-release"

start_server interrupted "$address" 32 --stall-fixture
interrupt_log="$report/interrupted-client.log"
timeout -k 2 18 ip netns exec "$client" "$peer" --interrupt-fixture "$address" \
    "$state/weak.sqlite" 32 8 >"$interrupt_log" 2>&1 &
client_pid=$!
await_marker "$server_pid" "$server_log" '^BODY_STALLED$'
kill -0 "$client_pid"
ip -n "$router" link set rs down
ip -n "$router" -o link show dev rs >"$report/interrupted-link.txt"
touch "$state/body-release"
await_marker "$server_pid" "$server_log" '^BODY_RELEASED$'
status=0
wait "$client_pid" || status=$?
client_pid=
if [ "$status" -ne 0 ] || ! grep -q '^INTERRUPTED records=24$' "$interrupt_log"; then
    cat "$interrupt_log" >&2
    exit 1
fi
kill "$server_pid"
wait "$server_pid" 2>/dev/null || true
server_pid=
ip -n "$router" link set rs up
round_trip restored "$client" "$address" "$state/weak.sqlite" 32 8 45
round_trip restored-reopen "$client" "$address" "$state/weak.sqlite" 32 0 45
for dev in rc rs; do
    ip netns exec "$router" tc -s qdisc show dev "$dev"
done >"$report/netem.txt"
cat "$report/results.tsv"
