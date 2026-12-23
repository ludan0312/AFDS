#!/system/bin/sh
umask 077
[ "$(getprop ro.product.cpu.abi)" = arm64-v8a ] || abort "AFDS requires ARM64"
[ "$(getprop ro.build.version.sdk)" -ge 28 ] || abort "AFDS requires API 28+"
set_perm_recursive "$MODPATH/bin" 0 0 0700 0700
for name in service.sh action.sh uninstall.sh; do
  set_perm "$MODPATH/$name" 0 0 0700
done
