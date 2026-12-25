#!/bin/sh
set -e

ssh-keygen -A >/dev/null

if [ -f /keys/authorized_keys ]; then
  install -d -m 700 -o qshell -g qshell /home/qshell/.ssh
  install -m 600 -o qshell -g qshell /keys/authorized_keys /home/qshell/.ssh/authorized_keys
fi

# AUTH_MODE narrows what the server accepts so each login path can be tested.
case "${AUTH_MODE:-any}" in
  keyboard) set -- -o PasswordAuthentication=no -o PubkeyAuthentication=no ;;
  both) set -- -o AuthenticationMethods=publickey,password ;;
  *) set -- ;;
esac

exec /usr/sbin/sshd -D -e "$@"
