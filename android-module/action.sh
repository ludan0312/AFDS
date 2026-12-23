#!/system/bin/sh
umask 077
ulimit -c 0 || exit 1
exec "${0%/*}/bin/afds-agent" halt
