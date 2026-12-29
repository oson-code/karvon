# A computer with systemd, for scripts/proofs/tun-app-linux.sh.
FROM debian:trixie-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
      curl dbus dnsmasq-base iproute2 jq pkexec polkitd procps python3 systemd \
      systemd-resolved util-linux \
    && rm -rf /var/lib/apt/lists/* \
    # Nothing here has hardware or a console.
    && systemctl mask getty.target console-getty.service systemd-udevd.service \
         systemd-logind.service systemd-timesyncd.service \
    && useradd --uid 1000 --create-home tester && useradd --uid 1001 --create-home stranger

STOPSIGNAL SIGRTMIN+3
# systemd sorts its services into groups, which Docker only lets it read at first.
CMD ["sh", "-c", "mount -o remount,rw /sys/fs/cgroup && exec /lib/systemd/systemd"]
