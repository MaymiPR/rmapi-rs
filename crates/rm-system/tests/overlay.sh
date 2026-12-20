#!/usr/bin/env bash
# Proves the lasting writes of crates/rm-system/src/persist.rs on real mounts shaped like a Paper Pro's, as root
# (CI runs it with sudo): a read-only ext4 root, an overlay on its etc whose upper layer is a tmpfs, and a tmpfs on a
# drop-in directory inside it, like xovi's. Then checks from outside: the change is in the root's own etc (what the
# next boot reads) and in the overlay (what the running system reads), the drop-in mount and the root's read-only flag
# are untouched, and the change is still there after the overlay is made anew (what a reboot does).
#
#   sudo crates/rm-system/tests/overlay.sh /path/to/the/test/binary
set -euo pipefail
bin=${1:?the test binary}
work=$(mktemp -d)
root=$work/root
cleanup() {
    for m in "$root/etc/systemd/system/xochitl.service.d" "$root/etc" "$work/volatile" "$work/view" "$root"; do
        umount -l "$m" 2>/dev/null || true
    done
    [ -n "${dev:-}" ] && losetup -d "$dev" 2>/dev/null
    rm -rf "$work"
}
trap cleanup EXIT
fail() { echo "FAIL: $*"; exit 1; }

truncate -s 32M "$work/root.img"
mkfs.ext4 -q -F "$work/root.img"
mkdir -p "$root" "$work/volatile" "$work/view"
# a writable device mounted read-only, like the tablet's root (mount -o ro,loop would write-protect the device too)
dev=$(losetup -f --show "$work/root.img")
mount "$dev" "$root"
mkdir -p "$root/etc/systemd/system/xochitl.service.d" "$root/usr/local"
printf '127.0.0.1 localhost\n' > "$root/etc/hosts"
echo gone > "$root/etc/gone"
umount "$root"
mount -o ro "$dev" "$root"
overlay() {
    mount -t tmpfs tmpfs "$work/volatile"
    mkdir -p "$work/volatile/etc" "$work/volatile/.etc-work"
    mount -t overlay overlay -o "lowerdir=$root/etc,upperdir=$work/volatile/etc,workdir=$work/volatile/.etc-work" "$root/etc"
}
overlay
mount -t tmpfs tmpfs "$root/etc/systemd/system/xochitl.service.d"
echo '[Service]' > "$root/etc/systemd/system/xochitl.service.d/00-xovi.conf"

# nothing reads etc through the overlay before the test writes, as on a first install
PERSIST_TEST_ROOT=$root "$bin" --ignored --exact persist::tests::lasting_and_running_writes_on_a_real_overlay --test-threads=1 --nocapture 2>&1 | tee "$work/test.out"
[ "${PIPESTATUS[0]}" -eq 0 ] || fail "the test failed"
grep -q 'read-only again' "$work/test.out" && fail "the tool could not make the root partition read-only again"

# the running system: the overlay shows the change, the drop-in is still mounted, the root is still read-only
grep -q '127.0.0.1 t.example' "$root/etc/hosts" || fail "the running hosts file lacks the change"
[ -f "$root/etc/systemd/system/t.service" ] || fail "the running system lacks the unit"
[ -e "$root/etc/gone" ] && fail "the running system still has the removed file"
mountpoint -q "$root/etc/systemd/system/xochitl.service.d" || fail "the drop-in mount is gone"
[ -f "$root/etc/systemd/system/xochitl.service.d/00-xovi.conf" ] || fail "the drop-in's file is gone"
options=$(findmnt -n -o OPTIONS "$root")
case $options in ro,* | ro) ;; *) fail "the root is no longer read-only: $options" ;; esac
touch "$root/usr/x" 2>/dev/null && fail "the root takes writes from outside"
# the partition itself (its superblock), not only this mount: the private view must have closed cleanly
super=$(findmnt -n -o FS-OPTIONS "$root")
case $super in ro,* | ro) ;; *) fail "the root partition is still writable underneath: $super" ;; esac
# the root partition's own etc (seen through a plain bind of the root, which carries no overlay)
mount --bind "$root" "$work/view"
grep -q '127.0.0.1 t.example' "$work/view/etc/hosts" || fail "the root's own hosts file lacks the change"
[ "$(readlink "$work/view/etc/systemd/system/multi-user.target.wants/t.service")" = /etc/systemd/system/t.service ] ||
    fail "the root's own etc lacks the enable link"
[ -e "$work/view/etc/gone" ] && fail "the root's own etc still has the removed file"
[ -f "$work/view/usr/local/t.crt" ] || fail "the root lacks the file outside etc"
umount "$work/view"
# a reboot: the overlay made anew with an empty upper layer
umount "$root/etc/systemd/system/xochitl.service.d" "$root/etc" "$work/volatile"
overlay
grep -q '127.0.0.1 t.example' "$root/etc/hosts" || fail "the change is gone after the overlay is made anew"
[ -f "$root/etc/systemd/system/t.service" ] || fail "the unit is gone after the overlay is made anew"
echo "ok   lasting and running writes on a real overlay"
