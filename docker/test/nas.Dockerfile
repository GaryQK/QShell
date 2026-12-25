# Test-only server laid out like a Synology NAS: Docker is outside the search
# path of SSH commands and of sudo, only root may use it, and SSH forwarding
# is turned off.
FROM qshell-test-ssh-docker

RUN mkdir -p /var/packages/ContainerManager/target/usr/bin \
 && mv /usr/local/bin/docker /var/packages/ContainerManager/target/usr/bin/docker \
 && ln -s /var/packages/ContainerManager/target/usr/bin/docker /usr/local/bin/docker \
 && delgroup qshell docker \
 && echo 'qshell ALL=(ALL) ALL' > /etc/sudoers.d/qshell \
 && echo 'Defaults secure_path="/usr/sbin:/usr/bin:/sbin:/bin"' > /etc/sudoers.d/path \
 && sed -i '/^AllowTcpForwarding/d' /etc/ssh/sshd_config \
 && printf 'AllowTcpForwarding no\nAllowStreamLocalForwarding no\nSetEnv PATH=/usr/bin:/bin:/usr/sbin:/sbin\n' >> /etc/ssh/sshd_config
