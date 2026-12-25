# Test-only server running systemd. Needs a privileged container.
FROM qshell-test-ssh

RUN apt-get update && apt-get install -y --no-install-recommends systemd systemd-sysv dbus \
 && rm -rf /var/lib/apt/lists/* \
 && systemctl enable ssh cron \
 && systemctl mask systemd-udevd systemd-logind getty.target console-getty systemd-networkd-wait-online \
 # sudo asks for a password here, unlike in the base image.
 && echo 'qshell ALL=(ALL) ALL' > /etc/sudoers.d/qshell \
 && ssh-keygen -A

STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/sbin/init"]
