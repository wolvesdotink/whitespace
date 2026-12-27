# A server as the provider hands it over: Ubuntu 26.04 with systemd and SSH.
FROM ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -qy systemd systemd-sysv dbus openssh-server curl python3 iproute2 \
  && DEBIAN_FRONTEND=noninteractive apt-get install -qy --no-install-recommends dovecot-imapd \
  && rm -f /etc/ssh/ssh_host_* && systemctl disable dovecot.service dovecot.socket \
  && systemctl mask systemd-udevd systemd-resolved systemd-networkd-wait-online getty@tty1
CMD ["/sbin/init"]
