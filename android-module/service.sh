#!/system/bin/sh
umask 077
ulimit -c 0 || exit 1
MODDIR=${0%/*}
[ ! -e "$MODDIR/disable" ] && [ ! -e "$MODDIR/remove" ] || exit 1
"$MODDIR/bin/afds-agent" serve </dev/null >/dev/null 2>&1 &
