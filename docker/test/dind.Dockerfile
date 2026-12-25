# Test-only server with its own Docker daemon (Docker in Docker).
FROM docker:29-dind

RUN apk add --no-cache openssh bash sudo tar gzip shadow \
 && adduser -D -s /bin/bash qshell && echo 'qshell:qshell-test' | chpasswd && addgroup qshell docker \
 # May use Docker only through sudo with a password.
 && adduser -D -s /bin/bash limited && echo 'limited:qshell-test' | chpasswd \
 && echo 'limited ALL=(ALL) ALL' > /etc/sudoers.d/limited \
 && sed -i 's/^#\?AllowTcpForwarding.*/AllowTcpForwarding yes/' /etc/ssh/sshd_config \
 && printf 'MaxStartups 100\nMaxSessions 100\n' >> /etc/ssh/sshd_config \
 && ssh-keygen -A \
 && printf '#!/bin/sh\n/usr/sbin/sshd\nexec dockerd-entrypoint.sh --tls=false\n' > /start.sh && chmod +x /start.sh

COPY demo /home/qshell/demo
RUN chown -R qshell /home/qshell/demo

ENV DOCKER_TLS_CERTDIR=
ENTRYPOINT ["/start.sh"]
