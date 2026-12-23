#!/system/bin/sh
umask 077
MODDIR=${0%/*}
ulimit -c 0 || exit 1
exec "$MODDIR/bin/afds-agent" uninstall
