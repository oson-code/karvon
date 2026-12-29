#!/bin/sh
# Removes the TUN helper together with the app, but keeps it when the app is only updated:
# deb says "remove" or "upgrade", rpm says how many versions stay.
helper=/usr/local/libexec/karvon/karvon-service
case "$1" in
  remove | 0) [ ! -x "$helper" ] || "$helper" uninstall || true ;;
esac
