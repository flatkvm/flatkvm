# Shared by the e2e runs; sourced, not run.

APP=org.flatkvm.E2e
DOMAIN=flatkvm-$APP
FLATKVM=${FLATKVM:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/target/debug/flatkvm}

step() { echo "::group::$*"; }
done_step() { echo "::endgroup::"; }
fail() { echo "::error::$*"; dump; exit 1; }

# What helps when a run goes wrong: libvirt's own log of the machine and
# the daemon's journal.
dump() {
    echo "::group::libvirt state"
    virsh --connect qemu:///system list --all || true
    tail -n 80 /var/log/libvirt/qemu/*.log 2>/dev/null || true
    # What a guest said on its console, where a run keeps it.
    tail -n 80 /var/lib/flatkvm-e2e/serial.log 2>/dev/null || true
    journalctl --unit libvirtd --no-pager --lines 60 2>/dev/null || true
    echo "::endgroup::"
}

domains() { virsh --connect qemu:///system list --all --name | sed '/^$/d'; }

# wait_for SECONDS DESCRIPTION COMMAND...: polls until the command succeeds.
wait_for() {
    local seconds=$1 what=$2
    shift 2
    local end=$((SECONDS + seconds))
    until "$@"; do
        [ "$SECONDS" -lt "$end" ] || fail "timed out after ${seconds}s waiting for $what"
        sleep 1
    done
}

domain_running() { virsh --connect qemu:///system list --name | grep -qx "$1"; }
