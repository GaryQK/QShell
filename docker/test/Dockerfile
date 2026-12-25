# Test-only SSH server. The credentials are public; never expose this container.
FROM debian:bookworm-slim

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      openssh-server sudo procps vim-tiny less locales cron tar gzip \
 && sed -i 's/# \(en_US.UTF-8\|zh_CN.UTF-8\)/\1/' /etc/locale.gen && locale-gen \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /run/sshd \
 && useradd -m -s /bin/bash qshell && echo 'qshell:qshell-test' | chpasswd \
 && echo 'qshell ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/qshell

# What a normal server install sets up; PAM hands it to login shells.
RUN echo 'LANG=en_US.UTF-8' > /etc/default/locale
ENV LANG=en_US.UTF-8
COPY sshd_config /etc/ssh/sshd_config
COPY entrypoint.sh /entrypoint.sh
RUN sed -i 's/\r$//' /entrypoint.sh /etc/ssh/sshd_config && chmod +x /entrypoint.sh

EXPOSE 22
ENTRYPOINT ["/entrypoint.sh"]
