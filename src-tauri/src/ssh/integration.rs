//! Tests against the containers in `docker/test`. Start them with
//! `docker compose up -d --build`, then run `cargo test -- --ignored`.

use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{sync::mpsc, time::timeout};

use super::{
    client::{connect, Connection, Route, Target},
    dial::ProxyEndpoint,
    prompt::{Answers, BoxFuture, Prompter, Question},
    terminal::{Exit, Input, Terminals},
};
use crate::{
    db::Db,
    error::{Error, Result},
    hosts::{AuthKind, HostSecret},
    proxies::ProxyKind,
};

const PASSWORD: &str = "qshell-test";

/// Trusts host keys unless told otherwise and replays scripted answers.
#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Option<&'static str>>>,
    reject_keys: bool,
    asked: Mutex<Vec<Question>>,
}

impl Script {
    fn new(answers: &[Option<&'static str>]) -> Arc<Self> {
        Arc::new(Self { answers: Mutex::new(answers.iter().copied().collect()), ..Default::default() })
    }

    fn asked(&self) -> Vec<Question> {
        self.asked.lock().unwrap().clone()
    }
}

impl Prompter for Script {
    fn ask(&self, question: Question) -> BoxFuture<'_, Answers> {
        let host_key = matches!(question, Question::HostKey { .. });
        self.asked.lock().unwrap().push(question);
        let answer = if host_key {
            (!self.reject_keys).then_some("trust")
        } else {
            self.answers.lock().unwrap().pop_front().expect("unexpected question")
        };
        Box::pin(async move { answer.map(|a| vec![a.to_owned()]) })
    }
}

fn key(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docker/test/keys").join(name);
    std::fs::read_to_string(path).expect("generate the test keys first")
}

fn target(address: &str, port: u16, auth: AuthKind, secret: HostSecret) -> Target {
    Target {
        label: "test".into(),
        address: address.into(),
        port,
        username: "qshell".into(),
        auth,
        secret,
    }
}

fn password(value: &str) -> HostSecret {
    HostSecret::new(Some(value.into()), None)
}

fn direct(hop: Target) -> Route {
    Route { proxy: None, hops: vec![hop] }
}

async fn run(route: Route, script: Arc<Script>) -> Result<String> {
    let connection = connect(Arc::new(Db::in_memory()), script, route).await?;
    let output = connection.exec("hostname").await?;
    assert_eq!(output.code, Some(0));
    Ok(String::from_utf8(output.stdout).unwrap().trim().to_owned())
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn batch_output_is_bounded_and_cancellation_does_not_disconnect_ssh() {
    use crate::ops::batch::execute;
    let route = direct(target("127.0.0.1", 22022, AuthKind::Password, password(PASSWORD)));
    let c = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    let out = execute(c.open_session().await.unwrap(), "printf '你好'; head -c 70000 /dev/zero >&2; exit 9", &token, Duration::from_secs(5)).await.unwrap();
    assert_eq!(out.code, Some(9));
    assert_eq!(out.stdout, "你好");
    assert_eq!(out.stderr.len(), 65536);
    assert!(out.truncated);
    assert!(matches!(execute(c.open_session().await.unwrap(), "sleep 2", &token, Duration::from_millis(50)).await, Err(Error::CommandTimeout)));
    token.cancel();
    assert!(matches!(execute(c.open_session().await.unwrap(), "date", &token, Duration::from_secs(2)).await, Err(Error::Cancelled)));
    assert_eq!(c.exec("true").await.unwrap().code, Some(0));
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn password_login_with_stored_and_prompted_passwords() {
    let hop = |p: &str| direct(target("127.0.0.1", 22022, AuthKind::Password, password(p)));
    assert_eq!(run(hop(PASSWORD), Script::new(&[])).await.unwrap(), "qshell-main");

    let script = Script::new(&[Some(PASSWORD)]);
    assert_eq!(run(hop("wrong"), script.clone()).await.unwrap(), "qshell-main");
    assert!(matches!(script.asked()[1], Question::Password { retry: true, .. }));

    let cancelled = run(hop("wrong"), Script::new(&[None])).await;
    assert!(matches!(cancelled, Err(Error::Cancelled)));
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn key_login_plain_and_encrypted() {
    let secret = HostSecret::new(None, Some(key("id_ed25519")));
    let route = direct(target("127.0.0.1", 22022, AuthKind::Key, secret));
    assert_eq!(run(route, Script::new(&[])).await.unwrap(), "qshell-main");

    let secret = HostSecret::new(None, Some(key("id_rsa_enc")));
    let route = direct(target("127.0.0.1", 22022, AuthKind::Key, secret));
    let script = Script::new(&[Some("nope"), Some("key-pass")]);
    assert_eq!(run(route, script).await.unwrap(), "qshell-main");
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn keyboard_interactive_and_two_step_login() {
    let route = direct(target("127.0.0.1", 22023, AuthKind::Password, password(PASSWORD)));
    run(route, Script::new(&[])).await.unwrap();

    let route = direct(target("127.0.0.1", 22023, AuthKind::Ask, HostSecret::default()));
    let script = Script::new(&[Some(PASSWORD)]);
    run(route, script.clone()).await.unwrap();
    assert!(matches!(script.asked()[1], Question::Keyboard { .. }));

    let mut secret = password(PASSWORD);
    secret.private_key = Some(key("id_ed25519"));
    let route = direct(target("127.0.0.1", 22024, AuthKind::Key, secret));
    run(route, Script::new(&[])).await.unwrap();
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn host_keys_are_remembered_and_changes_are_flagged() {
    let db = Arc::new(Db::in_memory());
    let route = || direct(target("127.0.0.1", 22022, AuthKind::Password, password(PASSWORD)));

    let refuse = Arc::new(Script { reject_keys: true, ..Default::default() });
    let result = connect(db.clone(), refuse, route()).await;
    assert!(matches!(result, Err(Error::HostKeyRejected)));

    let script = Script::new(&[]);
    connect(db.clone(), script.clone(), route()).await.unwrap();
    connect(db.clone(), script.clone(), route()).await.unwrap();
    assert_eq!(script.asked().len(), 1, "a trusted key must not prompt again");

    db.conn().execute("UPDATE known_hosts SET public_key = 'other'", []).unwrap();
    let refuse = Arc::new(Script { reject_keys: true, ..Default::default() });
    let result = connect(db, refuse.clone(), route()).await;
    assert!(matches!(result, Err(Error::HostKeyRejected)));
    let asked = refuse.asked();
    assert!(matches!(&asked[0], Question::HostKey { previous, .. } if !previous.is_empty()));
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn proxies_reach_a_private_host_by_name() {
    for (kind, port) in
        [(ProxyKind::Socks5, 22080), (ProxyKind::Socks4a, 22081), (ProxyKind::Http, 22082)]
    {
        let route = |pass: &str| Route {
            proxy: Some(ProxyEndpoint {
                kind,
                address: "127.0.0.1".into(),
                port,
                username: "proxyuser".into(),
                password: pass.into(),
            approved: true,
        }),
            hops: vec![target("ssh-private", 22, AuthKind::Password, password(PASSWORD))],
        };
        let host = run(route("proxypass"), Script::new(&[])).await;
        assert_eq!(host.unwrap(), "qshell-private", "{kind:?}");
        if kind != ProxyKind::Socks4a {
            let denied = run(route("wrong"), Script::new(&[])).await;
            assert!(matches!(denied, Err(Error::Proxy(_))), "{kind:?}");
        }
    }
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn jump_host_works_alone_and_behind_a_proxy() {
    let last = || target("ssh-private", 22, AuthKind::Password, password(PASSWORD));
    let route = Route {
        proxy: None,
        hops: vec![target("127.0.0.1", 22025, AuthKind::Password, password(PASSWORD)), last()],
    };
    assert_eq!(run(route, Script::new(&[])).await.unwrap(), "qshell-private");

    let route = Route {
        proxy: Some(ProxyEndpoint {
            kind: ProxyKind::Socks5,
            address: "127.0.0.1".into(),
            port: 22080,
            username: "proxyuser".into(),
            password: "proxypass".into(),
            approved: true,
        }),
        hops: vec![target("ssh-jump", 22, AuthKind::Password, password(PASSWORD)), last()],
    };
    assert_eq!(run(route, Script::new(&[])).await.unwrap(), "qshell-private");
}

struct Shell {
    id: &'static str,
    terminals: Arc<Terminals>,
    output: mpsc::UnboundedReceiver<Vec<u8>>,
    /// Output received but not matched yet.
    tail: Vec<u8>,
    all: Vec<u8>,
    exit: tokio::sync::oneshot::Receiver<Exit>,
}

impl Shell {
    async fn open(connection: Arc<Connection>) -> Self {
        Self::open_with(connection, None).await
    }

    async fn open_with(
        connection: Arc<Connection>,
        command: Option<(String, Option<zeroize::Zeroizing<String>>)>,
    ) -> Self {
        let terminals = Arc::new(Terminals::default());
        let reservation = terminals.reserve("t".into(), 80, 24).unwrap();
        let channel = connection.open_session().await.unwrap();
        let (sender, output) = mpsc::unbounded_channel();
        let (exit_sender, exit) = tokio::sync::oneshot::channel();
        reservation
            .start(connection, channel, command, move |d| sender.send(d).is_ok(), move |e| {
                let _ = exit_sender.send(e);
            })
            .await
            .unwrap();
        Self { id: "t", terminals, output, tail: vec![], all: vec![], exit }
    }

    fn send(&self, text: impl Into<Vec<u8>>) {
        self.terminals.send(self.id, Input::Data(text.into())).unwrap();
    }

    /// Reads until `marker` shows up and returns the bytes received meanwhile.
    async fn until(&mut self, marker: &str) -> usize {
        let mut total = 0;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let found = self.tail.windows(marker.len()).position(|w| w == marker.as_bytes());
            if let Some(at) = found {
                self.tail.drain(..at + marker.len());
                return total;
            }
            let keep = self.tail.len().saturating_sub(4096);
            self.tail.drain(..keep);
            let data = tokio::time::timeout_at(deadline, self.output.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!("no {marker:?} in {:?}", String::from_utf8_lossy(&self.tail))
                })
                .expect("terminal ended early");
            self.terminals.ack(self.id, data.len());
            total += data.len();
            self.tail.extend_from_slice(&data);
            if self.all.len() < 100_000 {
                self.all.extend_from_slice(&data);
            }
        }
    }
}

async fn shell() -> Shell {
    let route = direct(target("127.0.0.1", 22022, AuthKind::Password, password(PASSWORD)));
    let connection =
        connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
    Shell::open(connection).await
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn terminal_echo_resize_unicode_and_exit() {
    let mut shell = shell().await;
    shell.terminals.send("t", Input::Resize(132, 43)).unwrap();
    // The arithmetic keeps the marker out of the echoed command line.
    shell.send("stty size; echo 中文-$((40+2))\r");
    shell.until("43 132").await;
    shell.until("中文-42").await;
    shell.send("exit 7\r");
    let exit = timeout(Duration::from_secs(10), shell.exit).await.unwrap().unwrap();
    assert_eq!(exit, Exit { code: Some(7), lost: false });
    assert!(shell.terminals.send("t", Input::Close).is_err(), "must be unregistered");
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn terminal_survives_a_flood_and_a_large_paste() {
    let mut shell = shell().await;
    shell.send("head -c 20000000 /dev/zero | tr '\\0' x; echo; echo done-$((1+1))\r");
    assert!(shell.until("done-2").await > 20_000_000);

    shell.send("stty -icanon; head -c 300000 | wc -c; stty icanon; echo end-$((1+2))\r");
    tokio::time::sleep(Duration::from_millis(500)).await;
    shell.send(vec![b'y'; 300_000]);
    shell.until("end-3").await;
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn output_pauses_when_the_ui_stops_acknowledging() {
    let mut shell = shell().await;
    shell.send("yes\r");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut received = 0;
    while let Ok(data) = shell.output.try_recv() {
        received += data.len();
    }
    assert!(received < 3 * 1024 * 1024, "{received} bytes without an ack");
    shell.terminals.ack("t", received);
    shell.send("\x03");
    shell.send("echo stopped-$((2+2))\r");
    shell.until("stopped-4").await;
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn transport_loss_replaces_the_pooled_login_and_reopens_the_same_sftp_path() {
    use crate::{sftp::Files, ssh::Sessions, vault::{SystemKeyStore, Vault}};
    use tokio::net::{TcpListener, TcpStream};
    // Cut only the test client's local TCP connection, never stop the SSH server.
    let listener = Arc::new(TcpListener::bind("127.0.0.1:0").await.unwrap());
    let address = format!("qshell@{}", listener.local_addr().unwrap());
    let accept = || {
        let listener = listener.clone();
        tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut fixture = TcpStream::connect("127.0.0.1:22022").await.unwrap();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut fixture).await;
        })
    };
    let db = Arc::new(Db::in_memory());
    let vault = Vault::new(Box::new(SystemKeyStore));
    let sessions = Sessions::default();
    let files = Files::default();
    let (id, _) = sessions.add_quick(&address, Some(PASSWORD.into())).unwrap();
    let script = Script::new(&[]);
    let login = || sessions.get(&db, &vault, script.clone(), &id);
    let sftp = || files.get(&sessions, &db, &vault, script.clone(), &id);
    let first = accept();
    let old = login().await.unwrap();
    let mut shell = Shell::open(old.clone()).await;
    shell.send("echo live-$((6*7))\r");
    shell.until("live-42").await;
    let path = files.list(&id, sftp().await.unwrap(), "/etc").await.unwrap().path;
    first.abort();
    let exit = timeout(Duration::from_secs(8), shell.exit).await.unwrap().unwrap();
    assert!(exit.lost && exit.code.is_none());
    let second = accept();
    let fresh = login().await.unwrap();
    assert!(!Arc::ptr_eq(&old, &fresh));
    let mut shell = Shell::open(fresh.clone()).await;
    shell.send("echo back-$((6*7))\r");
    shell.until("back-42").await;
    let remote = sftp().await.unwrap();
    assert!(Arc::ptr_eq(&remote.connection, &fresh));
    assert_eq!(files.list(&id, remote, &path).await.unwrap().path, path);
    shell.send("exit\r");
    assert!(!timeout(Duration::from_secs(5), shell.exit).await.unwrap().unwrap().lost);
    second.abort();
}

#[tokio::test]
#[ignore = "needs docker/test"]
async fn terminal_close_does_not_need_an_ack_from_a_disposed_pane() {
    let mut shell = shell().await;
    shell.send("head -c 4000000 /dev/zero\r");
    timeout(Duration::from_secs(10), async {
        let mut pending = 0;
        while pending <= 1024 * 1024 {
            pending += shell.output.recv().await.unwrap().len();
        }
    }).await.unwrap();
    shell.terminals.send("t", Input::Close).unwrap();
    let exit = timeout(Duration::from_secs(3), shell.exit).await.unwrap().unwrap();
    assert!(!exit.lost);
    assert!(shell.terminals.send("t", Input::Close).is_err());
}

mod files {
    use std::path::PathBuf;

    use super::*;
    use crate::sftp::{
        transfer::{Direction, OnConflict, State, Transfers, Update},
        Remote,
    };

    /// A scratch folder on the server and one on this computer.
    struct Bench {
        remote: Arc<Remote>,
        dir: String,
        local: PathBuf,
        transfers: Arc<Transfers>,
    }

    async fn bench() -> Bench {
        let route = direct(target("127.0.0.1", 22022, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let channel = connection.open_session().await.unwrap();
        let remote = Arc::new(Remote::open(connection, channel).await.unwrap());
        let id = uuid::Uuid::new_v4().to_string();
        remote.create_dir("/tmp", &id).await.unwrap();
        let local = std::env::temp_dir().join(format!("qshell-{id}"));
        std::fs::create_dir_all(&local).unwrap();
        Bench { remote, dir: format!("/tmp/{id}"), local, transfers: Arc::default() }
    }

    impl Bench {
        async fn sh(&self, command: &str) -> String {
            let out = self.remote.connection.exec(&format!("cd {} && {command}", self.dir)).await.unwrap();
            assert_eq!(out.code, Some(0), "{command}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        }

        fn start(&self, up: bool, source: &str, to: &str, on_conflict: OnConflict) -> (String, mpsc::UnboundedReceiver<Update>) {
            let (sender, updates) = mpsc::unbounded_channel();
            let direction = if up { Direction::Upload } else { Direction::Download };
            let id = self.transfers.spawn(
                self.remote.clone(), direction, source.into(), to.into(), on_conflict,
                Arc::new(move |u| drop(sender.send(u))),
            );
            (id, updates)
        }

        async fn finish(mut updates: mpsc::UnboundedReceiver<Update>) -> Update {
            let mut last = None;
            timeout(Duration::from_secs(60), async {
                while let Some(update) = updates.recv().await {
                    last = Some(update);
                }
            })
            .await
            .expect("transfer stalled");
            last.unwrap()
        }

        async fn transfer(&self, up: bool, source: &str, to: &str, on_conflict: OnConflict) -> Update {
            Self::finish(self.start(up, source, to, on_conflict).1).await
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.local);
        }
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn editor_detects_same_second_changes_and_aborts_on_failed_backup() {
        let b = bench().await;
        b.sh("echo aaa > a; echo bbb > b; touch -t 202202020202 a b; ln -s a link").await;
        let path = format!("{}/link", b.dir);
        let old = b.remote.read_text(&path).await.unwrap();
        b.sh("echo bbb > a; touch -r b a").await;
        let result = b.remote.write_text(&path, "draft", &old.revision, |_| panic!("stale")).await;
        assert!(matches!(result, Err(Error::Conflict)));
        let new = b.remote.read_text(&path).await.unwrap();
        assert_eq!(old.identity, new.identity);
        let result = b.remote.write_text(&path, "draft", &new.revision, |_| Err(Error::VaultLocked)).await;
        assert!(matches!(result, Err(Error::VaultLocked)));
        assert_eq!(b.sh("cat a; ls -A | wc -l").await, "bbb\n3");
        b.sh("ln -sfn b link").await;
        assert_ne!(new.identity, b.remote.read_text(&path).await.unwrap().identity);
        assert!(matches!(b.remote.write_text(&path, "draft", &new.revision, |_| Ok(())).await, Err(Error::Conflict)));
        assert!(matches!(b.remote.write_text(&path, "draft\0", &new.revision, |_| Ok(())).await, Err(Error::NotText)));
        assert!(matches!(b.remote.write_text(&path, &"a".repeat(2097153), &new.revision, |_| Ok(())).await, Err(Error::TooLarge)));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn browse_edit_and_delete() {
        let b = bench().await;
        b.sh("mkdir -p sub/deep outside && echo keep > outside/keep && ln -s ../outside sub/link && echo x > sub/deep/f && echo one > '中 文.conf' && chmod 640 '中 文.conf' && ln -s '中 文.conf' alias").await;
        let listing = b.remote.list(&b.dir).await.unwrap();
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["outside", "sub", "alias", "中 文.conf"]);
        let sub = b.remote.list(&format!("{}/sub", b.dir)).await.unwrap();
        assert!(sub.entries.iter().any(|e| e.name == "link" && e.is_link && e.is_dir));

        let alias = format!("{}/alias", b.dir);
        let file = b.remote.read_text(&alias).await.unwrap();
        assert_eq!(file.text, "one\n");
        let saved = b.remote.write_text(&alias, "two\n", &file.revision, |old| {
            assert_eq!(old.text, "one\n");
            Ok(())
        }).await.unwrap();
        assert_eq!(b.sh("cat '中 文.conf'; stat -c %a '中 文.conf'; readlink alias; ls -A | wc -l").await, "two\n640\n中 文.conf\n4");
        b.sh("touch -d '2001-01-01' '中 文.conf'").await;
        let stale = b.remote.write_text(&alias, "three", &saved, |_| panic!("stale capture")).await;
        assert!(matches!(stale, Err(Error::Conflict)));

        b.sh("head -c 2100000 /dev/zero | tr '\\0' a > big; printf 'a\\000b' > bin").await;
        assert!(matches!(b.remote.read_text(&format!("{}/big", b.dir)).await, Err(Error::TooLarge)));
        assert!(matches!(b.remote.read_text(&format!("{}/bin", b.dir)).await, Err(Error::NotText)));

        b.remote.chmod(&format!("{}/big", b.dir), 0o600).await.unwrap();
        assert_eq!(b.sh("stat -c %a big").await, "600");
        assert!(matches!(b.remote.rename(&format!("{}/big", b.dir), "bin").await, Err(Error::Exists(_))));
        b.remote.rename(&format!("{}/big", b.dir), "huge").await.unwrap();

        b.remote.delete(&format!("{}/sub", b.dir)).await.unwrap();
        assert_eq!(b.sh("cat outside/keep; test ! -e sub && echo gone").await, "keep\ngone");
        assert!(matches!(b.remote.create_file("/etc", "x").await, Err(Error::Denied)));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn file_actions_are_exclusive_and_stay_in_sftp() {
        let b = bench().await;
        b.sh("mkdir src dst; echo value > 'src/test with spaces'").await;
        let source = format!("{}/src",b.dir);
        let dest=format!("{}/dst",b.dir);
        let paths=std::slice::from_ref(&source);
        b.remote.action(paths,&dest,"copy").await.unwrap();
        assert!(b.remote.action(paths,&dest,"copy").await.is_err());
        assert!(b.remote.action(paths,&source,"copy").await.is_err());
        b.remote.action(paths,&b.dir,"pack").await.unwrap();
        b.remote.action(&[format!("{source}.tar.gz")],&dest,"extract").await.unwrap();
        assert_eq!(b.sh("cat 'dst/src.tar.gz.unpacked/src/test with spaces'").await,"value");
        b.remote.action(&[format!("{source}/test with spaces")],&dest,"move").await.unwrap();
        assert_eq!(b.sh("cat 'dst/test with spaces'").await,"value");
        let report = crate::ops::diagnostics::inspect(&b.remote.connection).await;
        let json=serde_json::to_value(report).unwrap();
        assert_eq!(json["sftp"],"ok");
        assert_eq!(json["checks"]["shell"],true);
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn large_folders_are_complete_and_the_extra_channel_is_reused() {
        let b = bench().await;
        b.sh("seq -f 'a-file-with-a-long-name-%05g' 1 3000 | xargs touch; mkdir sub; ln -s sub link; mkdir locked; chmod 0 locked").await;
        for _ in 0..2 {
            let listing = b.remote.list(&b.dir).await.unwrap();
            assert_eq!(listing.entries.len(), 3003);
            let names: std::collections::HashSet<_> = listing.entries.iter().map(|e| &e.name).collect();
            assert_eq!(names.len(), 3003, "no name may be missing or doubled");
            assert!(listing.entries.iter().any(|e| e.name == "link" && e.is_link && e.is_dir));
            assert!(listing.entries.iter().all(|e| e.owner == "qshell"));
        }
        let channels = b.remote.connection.exec("pgrep -P $PPID -c sftp || true").await.unwrap();
        assert!(String::from_utf8_lossy(&channels.stdout).trim().parse::<u32>().unwrap() <= 2);
        let locked = b.remote.list(&format!("{}/locked", b.dir)).await;
        assert!(matches!(locked, Err(Error::Denied)));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn folders_download_side_by_side_and_clean_up_after_errors() {
        let b = bench().await;
        b.sh("for d in 1 2 3; do mkdir -p t/d$d/e; for f in $(seq 60); do echo $d-$f > t/d$d/e/$f; done; done; : > t/empty; mkdir t/none; ln -s /etc t/link").await;
        let local = b.local.to_str().unwrap();
        let down = b.transfer(false, &format!("{}/t", b.dir), local, OnConflict::Ask).await;
        assert_eq!((down.state, down.done), (State::Done, down.total));
        let root = b.local.join("t");
        for d in 1..=3 {
            for f in 1..=60 {
                assert_eq!(std::fs::read_to_string(root.join(format!("d{d}/e/{f}"))).unwrap(), format!("{d}-{f}\n"));
            }
        }
        assert!(root.join("none").is_dir() && root.join("empty").is_file() && !root.join("link").exists());

        // One unreadable file fails the job, without partial files left behind.
        b.sh("chmod 0 t/d2/e/30; for f in 1 2 3; do head -c 30000000 /dev/zero > t/big$f; done").await;
        std::fs::remove_dir_all(&root).unwrap();
        let failed = b.transfer(false, &format!("{}/t", b.dir), local, OnConflict::Ask).await;
        assert_eq!(failed.state, State::Failed { error: Error::Denied });
        let leftovers = |dir: &Path| walk(dir).into_iter().filter(|p| p.to_string_lossy().contains(".qshell-part")).count();
        assert_eq!(leftovers(&root), 0);

        // The same after a cancellation.
        b.sh("chmod 644 t/d2/e/30").await;
        std::fs::remove_dir_all(&root).unwrap();
        let (id, mut updates) = b.start(false, &format!("{}/t", b.dir), local, OnConflict::Ask);
        while updates.recv().await.unwrap().done < 1_000_000 {}
        b.transfers.cancel(&id);
        assert_eq!(Bench::finish(updates).await.state, State::Cancelled);
        assert_eq!(leftovers(&root), 0);

        // Deleting removes the link, not what it points to.
        b.remote.delete(&format!("{}/t", b.dir)).await.unwrap();
        assert_eq!(b.sh("ls -A; test -f /etc/passwd && echo safe").await, "safe");
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().flat_map(|e| {
            let path = e.path();
            if path.is_dir() { walk(&path) } else { vec![path] }
        }).collect()
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn files_round_trip_intact() {
        let b = bench().await;
        b.sh("head -c 30000000 /dev/urandom > 'big file.bin'").await;
        let sum = b.sh("sha256sum < 'big file.bin'").await;
        let local = b.local.to_str().unwrap();
        let down = b.transfer(false, &format!("{}/big file.bin", b.dir), local, OnConflict::Ask).await;
        assert_eq!((down.state, down.done, down.total), (State::Done, 30_000_000, 30_000_000));

        let path = b.local.join("big file.bin");
        let path = path.to_str().unwrap();
        let asked = b.transfer(true, path, &b.dir, OnConflict::Ask).await;
        assert_eq!(asked.state, State::Failed { error: Error::Exists("big file.bin".into()) });
        assert_eq!(b.transfer(true, path, &b.dir, OnConflict::Rename).await.state, State::Done);
        assert_eq!(b.sh("sha256sum < 'big file (1).bin'").await, sum);
        assert_eq!(b.transfer(true, path, &b.dir, OnConflict::Overwrite).await.state, State::Done);
        assert_eq!(b.sh("sha256sum < 'big file.bin'; ls -A | wc -l").await, format!("{sum}\n2"));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    #[cfg(desktop)]
    async fn pane_round_trip_preserves_existing_files() {
        let b = bench().await;
        let tree = b.local.join("资料");
        std::fs::create_dir_all(tree.join("a/empty")).unwrap();
        std::fs::write(tree.join("a/data.txt"), "original").unwrap();
        let start = |direction, relative: &str, remote_path: &str, conflict| {
            let (sender, updates) = mpsc::unbounded_channel();
            b.transfers.spawn_pane(
                b.remote.clone(), direction, (b.local.canonicalize().unwrap(), relative.into()),
                remote_path.into(), conflict, Arc::new(move |u| drop(sender.send(u))),
            );
            Bench::finish(updates)
        };
        let up = start(Direction::Upload, "资料", &b.dir, OnConflict::Ask).await;
        assert_eq!(up.state, State::Done);
        let existing = State::Failed { error: Error::Exists("资料".into()) };
        assert_eq!(start(Direction::Upload, "资料", &b.dir, OnConflict::Ask).await.state, existing);
        b.sh("echo changed > 资料/a/data.txt").await;
        let from = format!("{}/资料", b.dir);
        assert_eq!(start(Direction::Download, "", &from, OnConflict::Ask).await.state, existing);
        assert_eq!(start(Direction::Download, "", &from, OnConflict::Rename).await.state, State::Done);
        assert_eq!(std::fs::read_to_string(tree.join("a/data.txt")).unwrap(), "original");
        assert_eq!(std::fs::read_to_string(b.local.join("资料 (1)/a/data.txt")).unwrap(), "changed\n");
        assert!(b.local.join("资料 (1)/a/empty").is_dir());
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn folders_round_trip_through_the_archive_path() {
        let b = bench().await;
        let tree = b.local.join("it's a 项目");
        std::fs::create_dir_all(tree.join("a/空")).unwrap();
        for i in 0..300 {
            std::fs::write(tree.join(format!("a/{i}.txt")), format!("{i}").repeat(i)).unwrap();
        }
        let up = b.transfer(true, tree.to_str().unwrap(), &b.dir, OnConflict::Ask).await;
        assert_eq!((up.state, up.done), (State::Done, up.total));
        assert_eq!(b.sh("find . -type f | wc -l; test -d \"it's a 项目/a/空\" && wc -c < \"it's a 项目/a/299.txt\"").await, "300\n897");

        let back = b.local.join("back");
        std::fs::create_dir(&back).unwrap();
        let down = b.transfer(false, &format!("{}/it's a 项目", b.dir), back.to_str().unwrap(), OnConflict::Ask).await;
        assert_eq!((down.state, down.done), (State::Done, up.total));
        assert_eq!(std::fs::read_to_string(back.join("it's a 项目/a/42.txt")).unwrap(), "42".repeat(42));
    }

    async fn pause_and_stop(b: &Bench, id: &str, mut rx: mpsc::UnboundedReceiver<Update>) {
        timeout(Duration::from_secs(15), async {
            while b.transfers.bytes_copied(id).is_some_and(|n| n < 9 * 1024 * 1024) {
                tokio::task::yield_now().await;
            }
            b.transfers.pause(id, true);
            while let Some(update) = rx.recv().await {
                if update.state == State::Paused {
                    break;
                }
                assert!(
                    matches!(update.state, State::Queued | State::Running),
                    "{update:?}"
                );
            }
            b.transfers.cancel(id);
            assert_eq!(Bench::finish(rx).await.state, State::Cancelled);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn durable_upload_survives_db_and_login_restart() {
        use crate::{
            sftp::transfer::recovery::upload::{self, Job, Record},
            vault::{tests::MemoryStore, Vault},
        };
        let b = bench().await;
        let path = b.local.join("test.db");
        let keys = MemoryStore::default();
        let init = || {
            let db = Arc::new(Db::open(&path).unwrap());
            let vault = Vault::new(Box::new(keys.clone()));
            assert!(vault.initialize(&db).unwrap().unlocked);
            (db, vault)
        };
        let (db, vault) = init();
        db.conn()
            .execute(
                "INSERT INTO hosts(id,name,address,port,username,auth,created_at,updated_at)
            VALUES('nas','NAS','127.0.0.1',22022,'qshell','ask',1,1)",
                [],
            )
            .unwrap();
        let source = b.local.join("durable.bin");
        let bytes: Vec<_> = (0..24 * 1024 * 1024 + 19).map(|i| (i % 251) as u8).collect();
        std::fs::write(&source, &bytes).unwrap();
        let job = Job::create(db.clone(), &vault, &b.remote, "nas".into(), source.clone(), b.dir.clone()).await.unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let id = job.spawn(&b.transfers, b.remote.clone(), Arc::new(move |u| drop(tx.send(u))));
        pause_and_stop(&b, &id, rx).await;
        drop((db, vault));
        let (db, vault) = init();
        let records = upload::list(&db, &vault).unwrap();
        let pending = serde_json::to_value(&records[0]).unwrap();
        let part = format!(".{id}.qshell-part");
        assert_eq!(pending["upload"], true);
        assert_eq!(pending["part"], format!("{}/{part}", b.dir));
        assert!(pending["done"].as_u64().unwrap() >= 8 * 1024 * 1024);
        assert_eq!(b.sh(&format!("test ! -e durable.bin && stat -c %a {part}")).await,"600");
        let next = bench().await;
        let reopen = || {
            Job::reopen(
                db.clone(),
                id.clone(),
                Record::load(&db, &vault, &id).unwrap(),
                &next.remote,
            )
        };
        db.conn().execute("UPDATE hosts SET port=12345", []).unwrap();
        assert!(matches!(reopen(), Err(Error::UploadChanged)));
        db.conn().execute("UPDATE hosts SET port=22022", []).unwrap();
        let run = async || {
            let job = reopen().unwrap();
            assert!(matches!(reopen(), Err(Error::DownloadBusy)));
            let (tx, rx) = mpsc::unbounded_channel();
            job.spawn(
                &next.transfers,
                next.remote.clone(),
                Arc::new(move |u| drop(tx.send(u))),
            );
            Bench::finish(rx).await.state
        };
        b.sh("echo keep > durable.bin").await;
        assert!(matches!(run().await, State::Failed { error: Error::Exists(_) }));
        assert_eq!(b.sh("cat durable.bin && rm durable.bin").await, "keep");
        let changed = State::Failed { error: Error::UploadChanged };
        let stamp = std::fs::metadata(&source).unwrap().modified().unwrap();
        for byte in [99, 0] {
            let mut file = std::fs::OpenOptions::new().write(true).open(&source).unwrap();
            std::io::Write::write_all(&mut file, &[byte]).unwrap();
            file.set_modified(stamp).unwrap();
            drop(file);
            if byte != 0 { assert_eq!(run().await, changed); }
        }
        b.sh(&format!("printf X | dd of={part} conv=notrunc 2>/dev/null")).await;
        assert_eq!(run().await, changed);
        b.sh(&format!("head -c 1 /dev/zero | dd of={part} conv=notrunc 2>/dev/null")).await;
        b.sh(&format!("chmod 644 {part}")).await;
        assert_eq!(run().await, changed);
        b.sh(&format!("chmod 600 {part}")).await;
        assert_eq!(run().await, State::Done);
        assert_eq!(b.sh("ls -A").await, "durable.bin");
        assert!(next.remote.sftp.read(format!("{}/durable.bin", b.dir)).await.unwrap() == bytes);
        assert!(upload::list(&db, &vault).unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn durable_download_survives_db_and_login_restart() {
        use crate::{
            sftp::transfer::recovery::{self, Job, Record},
            vault::{tests::MemoryStore, Vault},
        };
        let b = bench().await;
        let path = b.local.join("test.db");
        let keys = MemoryStore::default();
        let init = || {
            let db = Arc::new(Db::open(&path).unwrap());
            let vault = Vault::new(Box::new(keys.clone()));
            assert!(vault.initialize(&db).unwrap().unlocked);
            (db, vault)
        };
        let (db, vault) = init();
        db.conn()
            .execute(
                "INSERT INTO hosts(id,name,address,port,username,auth,created_at,updated_at)
            VALUES('nas','NAS','127.0.0.1',22022,'qshell','ask',1,1)",
                [],
            )
            .unwrap();
        let source = format!("{}/durable.bin", b.dir);
        let bytes: Vec<_> = (0..24 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        b.remote.sftp.write(source.as_str(), &bytes).await.unwrap();
        let job = Job::create(
            db.clone(),
            &vault,
            &b.remote,
            "nas".into(),
            source,
            b.local.clone(),
        )
        .await
        .unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let id = job.spawn(
            &b.transfers,
            b.remote.clone(),
            Arc::new(move |u| drop(tx.send(u))),
        );
        pause_and_stop(&b, &id, rx).await;
        drop((db, vault));
        let (db, vault) = init();
        let records = recovery::list(&db, &vault).unwrap();
        assert_eq!(records.len(), 1);
        let pending = serde_json::to_value(&records[0]).unwrap();
        assert!(pending["done"].as_u64().unwrap() >= 8 * 1024 * 1024);
        let part = PathBuf::from(pending["part"].as_str().unwrap());
        let next = bench().await;
        let reopen = || {
            Job::reopen(
                db.clone(),
                id.clone(),
                Record::load(&db, &vault, &id).unwrap(),
                &next.remote,
            )
        };
        db.conn().execute("UPDATE hosts SET port=12345", []).unwrap();
        assert!(matches!(reopen(), Err(Error::DownloadChanged)));
        db.conn().execute("UPDATE hosts SET port=22022", []).unwrap();
        let destination = b.local.join("durable.bin");
        std::fs::write(&destination, "keep").unwrap();
        assert!(matches!(reopen(), Err(Error::Exists(_))));
        assert_eq!(std::fs::read(&destination).unwrap(), b"keep");
        std::fs::remove_file(&destination).unwrap();
        let run = async || {
            let job = reopen().unwrap();
            assert!(matches!(reopen(), Err(Error::DownloadBusy)));
            let (tx, rx) = mpsc::unbounded_channel();
            job.spawn(
                &next.transfers,
                next.remote.clone(),
                Arc::new(move |u| drop(tx.send(u))),
            );
            Bench::finish(rx).await.state
        };
        let original = std::fs::read(&part).unwrap();
        let mut changed = original.clone();
        changed[17] ^= 1;
        std::fs::write(&part, &changed).unwrap();
        assert_eq!(
            run().await,
            State::Failed {
                error: Error::DownloadChanged
            }
        );
        std::fs::write(&part, &original).unwrap();
        assert_eq!(run().await, State::Done);
        assert!(!part.exists());
        assert!(std::fs::read(destination).unwrap() == bytes);
        assert!(recovery::list(&db, &vault).unwrap().is_empty());

        // A replaced temporary file must never be resumed or removed. Forgetting
        // just the record is possible even if the original disk has gone away.
        b.sh("echo example > second.bin").await;
        let new_file = async || {
            Job::create(
                db.clone(),
                &vault,
                &next.remote,
                "nas".into(),
                format!("{}/second.bin", b.dir),
                b.local.clone(),
            )
            .await
            .unwrap()
        };
        let job = new_file().await;
        let path = b.local.join(format!(".{}.qshell-part", job.id));
        assert!(matches!(
            recovery::discard(&db, &vault, &job.id, true),
            Err(Error::DownloadBusy)
        ));
        let id = job.id.clone();
        drop(job);
        std::fs::rename(&path, b.local.join("original.part")).unwrap();
        std::fs::write(&path, "keep").unwrap();
        assert!(matches!(
            recovery::discard(&db, &vault, &id, true),
            Err(Error::DownloadChanged)
        ));
        recovery::discard(&db, &vault, &id, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");
        let job = new_file().await;
        let id = job.id.clone();
        drop(job);
        recovery::discard(&db, &vault, &id, true).unwrap();
        assert!(!b.local.join(format!(".{id}.qshell-part")).exists());
        assert!(recovery::list(&db, &vault).unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn limits_apply_to_actual_file_data_in_both_directions() {
        let b = bench().await;
        let policy = crate::sftp::transfer::Policy { parallel: 1, kib: 128, retries: 0 };
        b.transfers.configure(&Db::in_memory(), policy).unwrap();
        let upload = b.local.join("limited.bin");
        std::fs::write(&upload, vec![1u8; 65536]).unwrap();
        let started = std::time::Instant::now();
        let result = b.transfer(true, upload.to_str().unwrap(), &b.dir, OnConflict::Ask).await;
        assert_eq!(result.state, State::Done);
        assert!(started.elapsed() >= Duration::from_millis(490));
        let started = std::time::Instant::now();
        let result = b.transfer(false, &format!("{}/limited.bin",b.dir), b.local.to_str().unwrap(), OnConflict::Rename).await;
        assert_eq!(result.state, State::Done);
        assert!(started.elapsed() >= Duration::from_millis(490));
        assert_eq!(std::fs::read(b.local.join("limited (1).bin")).unwrap(), vec![1u8; 65536]);
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn resumes_a_paused_download_on_a_new_sftp_channel() {
        let b = bench().await;
        let size = 16 * 1024 * 1024;
        let bytes: Vec<_> = (0..size).map(|n| (n % 251) as u8).collect();
        let path = format!("{}/checkpoint.bin", b.dir);
        use tokio::io::AsyncWriteExt;
        let mut file = b.remote.sftp.create(path.as_str()).await.unwrap();
        file.write_all(&bytes).await.unwrap();
        file.shutdown().await.unwrap();
        let job = b.start(false, &path, b.local.to_str().unwrap(), OnConflict::Ask);
        interrupt_and_resume(&b, job, size).await;
        assert!(std::fs::read(b.local.join("checkpoint.bin")).unwrap() == bytes);
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn resumes_a_paused_upload_on_a_new_sftp_channel() {
        let b = bench().await;
        let size = 16 * 1024 * 1024;
        let bytes: Vec<_> = (0..size).map(|n| (n % 251) as u8).collect();
        let path = b.local.join("checkpoint.bin");
        std::fs::write(&path, &bytes).unwrap();
        let job = b.start(true, path.to_str().unwrap(), &b.dir, OnConflict::Ask);
        interrupt_and_resume(&b, job, size).await;
        let connection = &b.remote.connection;
        let channel = connection.open_session().await.unwrap();
        let fresh = Remote::open(connection.clone(), channel).await.unwrap();
        assert!(fresh.sftp.read(format!("{}/checkpoint.bin", b.dir)).await.unwrap() == bytes);
        assert_eq!(b.sh("ls -A").await, "checkpoint.bin");
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn folder_transfers_share_one_new_channel_after_a_break() {
        let b = bench().await;
        const COUNT: usize = 12;
        let size = 4 * 1024 * 1024;
        let bytes = |n: usize| (0..size).map(|i| ((i + n) % 251) as u8).collect::<Vec<_>>();
        let folder = b.local.join("many");
        std::fs::create_dir(&folder).unwrap();
        for n in 0..COUNT {
            std::fs::write(folder.join(format!("{n}.bin")), bytes(n)).unwrap();
        }
        let up = b.transfer(true, folder.to_str().unwrap(), &b.dir, OnConflict::Ask).await;
        assert_eq!(up.state, State::Done);
        std::fs::remove_dir_all(&folder).unwrap();
        let job = b.start(false, &format!("{}/many", b.dir), b.local.to_str().unwrap(), OnConflict::Ask);
        interrupt_and_resume(&b, job, size * COUNT).await;
        for n in 0..COUNT {
            assert!(std::fs::read(folder.join(format!("{n}.bin"))).unwrap() == bytes(n), "file {n}");
        }
        let channels = b.remote.connection.exec("pgrep -P $PPID -c sftp || true").await.unwrap();
        let open: u32 = String::from_utf8_lossy(&channels.stdout).trim().parse().unwrap();
        assert!(open <= 2, "{open} file channels are open");
    }

    async fn interrupt_and_resume(
        b: &Bench,
        (id, mut updates): (String, mpsc::UnboundedReceiver<Update>),
        size: usize,
    ) {
        // Pause on first progress. The test closes only the file channel belonging
        // to this bench, not the shared SSH login or any user session.
        timeout(Duration::from_secs(15), async {
            // The localhost transfer can finish faster than the 200 ms UI timer.
            // Windows directory entries can report zero until the writer closes.
            // Read the completed chunk count instead of polling file metadata.
            while b.transfers.bytes_copied(&id) == Some(0) {
                tokio::task::yield_now().await;
            }
            b.transfers.pause(&id, true);
            while let Some(update) = updates.recv().await {
                if update.state == State::Paused {
                    assert!(update.done > 0 && update.done < size as u64);
                    b.remote.sftp.close().await.unwrap();
                    b.transfers.pause(&id, false);
                    let result = Bench::finish(updates).await;
                    assert_eq!(result.state, State::Done);
                    assert_eq!(result.done, size as u64);
                    assert_eq!(result.resumes, 1);
                    return;
                }
            }
            panic!("transfer finished before pause");
        }).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn cancelling_leaves_nothing_behind() {
        let b = bench().await;
        b.sh("truncate -s 5G huge").await;
        let local = b.local.to_str().unwrap();
        let (id, mut updates) = b.start(false, &format!("{}/huge", b.dir), local, OnConflict::Ask);
        while updates.recv().await.unwrap().done == 0 {}
        b.transfers.cancel(&id);
        assert_eq!(Bench::finish(updates).await.state, State::Cancelled);
        assert_eq!(std::fs::read_dir(&b.local).unwrap().count(), 0);
        b.remote.delete(&format!("{}/huge", b.dir)).await.unwrap();
    }
}

mod ops_tests {
    use super::*;
    use crate::ops::{self, monitor, ServiceAction, Sudo};

    async fn open(port: u16) -> Arc<Connection> {
        let route = direct(target("127.0.0.1", port, AuthKind::Password, password(PASSWORD)));
        connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn metrics_stream_and_stop() {
        let connection = open(22022).await;
        let cancel = tokio_util::sync::CancellationToken::new();
        let (sender, mut samples) = mpsc::unbounded_channel();
        let channel = connection.open_session().await.unwrap();
        let task = tokio::spawn(monitor::watch(connection.clone(), channel, cancel.clone(), move |s| sender.send(s).is_ok()));
        let first = timeout(Duration::from_secs(10), samples.recv()).await.unwrap().unwrap();
        assert_eq!(first.host, "qshell-main");
        assert!(first.os.contains("Debian") && first.mem_total > first.mem_used && first.mem_used > 0);
        let second = timeout(Duration::from_secs(10), samples.recv()).await.unwrap().unwrap();
        assert!(!second.top.is_empty() && second.top.len() <= 5);
        assert!(second.tcp.is_some());
        assert!(!second.cores.is_empty() && second.uptime > 0 && (0.0..=100.0).contains(&second.cpu));
        cancel.cancel();
        timeout(Duration::from_secs(5), task).await.unwrap().unwrap().unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        let left = connection.exec("ps -eo args= | grep -c '^sh -c export LC_ALL' || true").await.unwrap();
        assert_eq!(String::from_utf8_lossy(&left.stdout).trim(), "0", "the remote loop must end");
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn processes_and_crontab() {
        let (connection, sudo) = (open(22022).await, Sudo::default());
        connection.exec("nohup sleep 4321 >/dev/null 2>&1 & sudo -n sh -c 'nohup sleep 4322 >/dev/null 2>&1 &'").await.unwrap();
        for command in ["sleep 4321", "sleep 4322"] {
            let list = ops::processes(&connection).await.unwrap();
            let pid = list.iter().find(|p| p.command == command).expect(command).pid;
            ops::kill(&connection, &sudo, "t", pid, false).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!ops::processes(&connection).await.unwrap().iter().any(|p| p.command.starts_with("sleep 432") && !p.state.starts_with('Z')));

        connection.exec("crontab -r").await.unwrap();
        assert_eq!(ops::schedules(&connection, &sudo, "t").await.unwrap().crontab, "");
        let table = "# 备份\n0 3 * * * /bin/true\n";
        ops::save_crontab(&connection, "", table).await.unwrap();
        assert_eq!(ops::schedules(&connection, &sudo, "t").await.unwrap().crontab, table);
        assert!(matches!(ops::save_crontab(&connection, "", "x").await, Err(Error::Conflict)));
        assert!(matches!(ops::save_crontab(&connection, table, "99 bad line").await, Err(Error::Command(_))));
        assert_eq!(ops::schedules(&connection, &sudo, "t").await.unwrap().crontab, table);
        connection.exec("crontab -r").await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn services_with_a_sudo_password() {
        let (connection, sudo) = (open(22026).await, Sudo::default());
        let state = async || ops::services(&connection).await.unwrap().into_iter().find(|s| s.name == "cron.service").unwrap();
        assert_eq!((state().await.active.as_str(), state().await.startup.as_str()), ("active", "enabled"));

        // Without a usable login password the user has to be asked.
        let login = connection.login_password.lock().await.take().unwrap();
        let stop = ops::service_action(&connection, &sudo, "t", "cron.service", ServiceAction::Stop).await;
        assert!(matches!(stop, Err(Error::NeedsSudo)));
        assert_eq!(login.value.as_str(), PASSWORD);
        assert!(matches!(sudo.unlock(&connection, "t", "wrong".into()).await, Err(Error::WrongPassword)));
        sudo.unlock(&connection, "t", PASSWORD.into()).await.unwrap();
        ops::service_action(&connection, &sudo, "t", "cron.service", ServiceAction::Stop).await.unwrap();
        assert_eq!(state().await.active, "inactive");
        ops::service_action(&connection, &sudo, "t", "cron.service", ServiceAction::Start).await.unwrap();
        assert_eq!(state().await.active, "active");
        assert!(ops::service_logs(&connection, &sudo, "t", "cron.service").await.unwrap().contains("cron"));

        // The password must never leak into the script's own input.
        let echoed = sudo.run(&connection, "t", "cat", b"payload").await.unwrap();
        assert_eq!(echoed.stdout, b"payload");
        let plain = open(22022).await;
        assert!(matches!(ops::services(&plain).await, Err(Error::Unsupported("systemd"))));
    }
}

mod docker_tests {
    use hyper::Method;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::{docker::Docker, ops::Sudo};

    async fn login(user: &str) -> Arc<Connection> {
        let mut hop = target("127.0.0.1", 22027, AuthKind::Password, password(PASSWORD));
        hop.username = user.into();
        connect(Arc::new(Db::in_memory()), Script::new(&[]), direct(hop)).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn compose_update_stops_at_a_failed_pull_without_calling_a_registry() {
        use crate::{compose::Document, ops::checked};
        let ssh = login("qshell").await;
        let directory = format!("/tmp/qshell-{}", uuid::Uuid::new_v4());
        let path = format!("{directory}/compose.yaml");
        checked(ssh.exec(&format!("mkdir {directory} && touch {path}")).await.unwrap()).unwrap();
        let doc = Document { name: "demo".into(), directory, files: vec![path.clone()], path };
        // Stand in for the CLI on the local test SSH host. No Docker mutation or network request.
        let command = doc.command("update").unwrap();
        for code in [0, 7] {
            let stub = format!("COMPOSE=record\nrecord() {{ echo \"$*\"; case \"$*\" in *' pull') return {code};; esac; }}\n");
            let output = ssh.exec(&(stub + &command)).await.unwrap();
            let lines = String::from_utf8(output.stdout).unwrap();
            assert_eq!(output.code, Some(code));
            assert!(lines.contains(" config -q\n"));
            assert!(lines.contains(" pull\n"));
            assert_eq!(lines.contains(" up -d\n"), code == 0);
        }
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn compose_editor_checks_overrides_and_prevents_stale_saves() {
        use crate::{compose::Document, ops::checked, sftp::transfer::quote};
        let conn = login("qshell").await;
        let directory = format!("/tmp/qshell demo's {}", uuid::Uuid::new_v4());
        let dir = quote(&directory);
        let path = format!("{directory}/override.yml");
        let doc = Document {
            name: "test".into(),
            files: vec![format!("{directory}/compose.yaml"), path.clone()],
            directory, path,
        };
        let original = "# test\nservices:\n  demo:\n    restart: always\n\n";
        let updated = "services:\n  demo:\n    restart: 'no'\n";
        let setup = format!("mkdir {dir} && cd {dir} && printf 'services:\\n  demo:\\n    image: nginx\\n' > compose.yaml && cat > override.yml && chmod 640 override.yml");
        checked(conn.exec_with(&setup,original.as_bytes()).await.unwrap()).unwrap();
        let snap = doc.read(&conn).await.unwrap();
        assert_eq!(snap.text, original);
        let rev = &snap.revision;
        let db = Db::in_memory();
        let vault = crate::vault::tests::open_vault(&db);
        let archive = crate::editor_history::Archive::new(&db, &vault, "test", &conn.peer, &doc).unwrap();
        assert!(doc.check_or_save(&conn,"services: [",rev,true,Some(&archive)).await.is_err());
        assert_eq!(doc.check_or_save(&conn,updated,rev,false,Some(&archive)).await.unwrap(), *rev);
        assert_eq!(doc.read(&conn).await.unwrap().text,original);
        assert!(archive.versions(false).unwrap().is_empty());
        let next = doc.check_or_save(&conn,updated,rev,true,Some(&archive)).await.unwrap();
        let history = serde_json::to_value(archive.versions(false).unwrap()).unwrap();
        assert_eq!(history[0]["text"], original);
        assert!(matches!(doc.check_or_save(&conn,original,rev,true,Some(&archive)).await, Err(Error::Conflict)));
        let after = doc.read(&conn).await.unwrap();
        assert_eq!((after.text, after.revision), (updated.into(), next.clone()));
        assert_eq!(archive.versions(false).unwrap().len(), 1);
        doc.check_or_save(&conn,history[0]["text"].as_str().unwrap(),&next,true,Some(&archive)).await.unwrap();
        assert_eq!(doc.read(&conn).await.unwrap().text,original);
        assert_eq!(archive.versions(false).unwrap().len(), 2);
        let change = format!("cd {dir} && stat -c %a override.yml && mv override.yml saved && ln -s saved override.yml");
        assert_eq!(checked(conn.exec(&change).await.unwrap()).unwrap(),"640");
        assert!(matches!(doc.read(&conn).await, Err(Error::Denied)));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn docker_disk_usage_and_original_image_are_read_only() {
        use crate::docker::report::Query;
        let (connection, docker, sudo) = (login("qshell").await, Docker::default(), Sudo::default());
        let report = Query::Usage.run(&docker, &connection, &sudo, "test").await.unwrap();
        assert!(report["images"]["total"].as_u64().is_some_and(|total| total > 0));
        assert!(report["images"]["rows"].is_array());
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn candidate_inspection_before_start() {
        let (connection, docker, sudo) = (login("qshell").await, Docker::default(), Sudo::default());
        let call = async |method: Method, path: &str, body| docker.call(&connection, &sudo, "t", method, path, body).await;
        // Use the fixture's preloaded image. Verify that the engine exposes the
        // read-only mounts and loopback bindings before starting the candidate.
        let body = serde_json::json!({
            "Image": "nginx:alpine", "Labels":{"io.qshell.template":"configured-v1"},
            "HostConfig": {
                "NetworkMode":"bridge", "RestartPolicy":{"Name":"no"},
                "PortBindings":{"80/tcp":[{"HostIp":"127.0.0.1","HostPort":"18080"}]},
                "Mounts":[{"Type":"bind","Source":"/home/qshell/demo","Target":"/demo","ReadOnly":true}]
            }
        });
        let made = call(Method::POST, "/containers/create", Some(&body)).await.unwrap();
        let id = made["Id"].as_str().unwrap();
        let info = call(Method::GET, &format!("/containers/{id}/json"), None).await.unwrap();
        call(Method::DELETE, &format!("/containers/{id}?v=1"), None).await.unwrap();
        assert_eq!(info["State"]["Running"], false);
        assert_eq!(info["Mounts"][0]["RW"], false);
        assert_eq!(info["Mounts"][0]["Destination"], "/demo");
        for field in ["Mounts", "PortBindings", "NetworkMode"] {
            assert_eq!(info["HostConfig"][field], body["HostConfig"][field]);
        }
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn api_over_the_forwarded_socket() {
        let (connection, docker, sudo) = (login("qshell").await, Docker::default(), Sudo::default());
        let name = format!("t-{}", uuid::Uuid::new_v4().simple());
        let body = serde_json::json!({ "Image": "redis:alpine", "Cmd": ["sh", "-c", "echo 你好; echo err >&2; sleep 600"] });
        let call = async |method: Method, path: &str, body| docker.call(&connection, &sudo, "t", method, path, body).await;
        let made = call(Method::POST, &format!("/containers/create?name={name}"), Some(&body)).await.unwrap();
        let id = made["Id"].as_str().unwrap().to_owned();
        let original = crate::docker::report::Query::Original { container:id.clone() }
            .run(&docker, &connection, &sudo, "t").await.unwrap();
        assert_eq!(original["tag"], "redis:alpine");
        assert!(original["imageId"].is_string());
        let tty = crate::docker::report::Query::LogTty { container: id.clone() }
            .run(&docker, &connection, &sudo, "t").await.unwrap();
        assert_eq!(tty, false);
        assert!(call(Method::POST, &format!("/containers/{id}/start"), None).await.unwrap().is_null());
        let listed = call(Method::GET, "/containers/json", None).await.unwrap();
        assert!(listed.as_array().unwrap().iter().any(|c| c["Id"] == id.as_str() && c["State"] == "running"));

        // In-place policy edits must not stop or replace the running instance.
        let before = call(Method::GET, &format!("/containers/{id}/json"), None).await.unwrap();
        let policies = [
            serde_json::json!({"RestartPolicy":{"Name":"on-failure","MaximumRetryCount":3}}),
            serde_json::json!({"RestartPolicy":{"Name":"no","MaximumRetryCount":0}}),
        ];
        for policy in &policies {
            call(Method::POST, &format!("/containers/{id}/update"), Some(policy)).await.unwrap();
            let info = call(Method::GET, &format!("/containers/{id}/json"), None).await.unwrap();
            assert_eq!(info["HostConfig"]["RestartPolicy"], policy["RestartPolicy"]);
            assert_eq!(info["State"]["StartedAt"], before["State"]["StartedAt"]);
            assert_eq!(info["State"]["Running"], true);
        }
        let stats = call(Method::GET, &format!("/containers/{id}/stats?stream=false"), None).await.unwrap();
        assert!(stats["read"].is_string() && stats["cpu_stats"].is_object());
        assert!(stats["memory_stats"].is_object());

        let (sender, mut chunks) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let path = format!("/containers/{id}/logs?stdout=1&stderr=1&follow=1");
        let follow = docker.stream(&connection, &sudo, "t", Method::GET, &path, true, cancel.clone(), move |d| sender.send(d).is_ok());
        let read = async {
            let mut text = vec![];
            while !(String::from_utf8_lossy(&text).contains("你好\n") && String::from_utf8_lossy(&text).contains("err\n")) {
                text.extend(chunks.recv().await.unwrap());
            }
            assert!(!text.contains(&0), "frame headers must be stripped");
            cancel.cancel();
        };
        let (done, ()) = timeout(Duration::from_secs(20), async { tokio::join!(follow, read) }).await.unwrap();
        done.unwrap();
        call(Method::DELETE, &format!("/containers/{id}?force=1"), None).await.unwrap();
        let missing = call(Method::GET, &format!("/containers/{id}/json"), None).await;
        assert!(matches!(missing, Err(Error::Command(m)) if m.contains("No such container")));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn api_through_sudo_when_the_socket_is_off_limits() {
        let (connection, docker, sudo) = (login("limited").await, Docker::default(), Sudo::default());
        let version = async || docker.call(&connection, &sudo, "t", Method::GET, "/version", None).await;
        assert!(version().await.unwrap()["ApiVersion"].is_string());
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "needs docker/test"]
async fn proxy_command_carries_the_connection() {
    let key = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docker/test/keys/id_ed25519");
    let command = format!(
        "ssh -i \"{}\" -p 22025 -o BatchMode=yes -o StrictHostKeyChecking=no \
         -o UserKnownHostsFile=/dev/null -W %h:%p qshell@127.0.0.1",
        key.display()
    );
    let route = Route {
        proxy: Some(ProxyEndpoint {
            kind: ProxyKind::Command,
            address: command,
            port: 0,
            username: String::new(),
            password: String::new(),
            approved: true,
        }),
        hops: vec![target("ssh-private", 22, AuthKind::Password, password(PASSWORD))],
    };
    assert_eq!(run(route, Script::new(&[])).await.unwrap(), "qshell-private");
}

mod forward_tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::{
        proxies::ProxyKind,
        ssh::{
            dial::dial,
            forward::{run as run_rule, Forward, ForwardKind},
        },
    };

    async fn start(port: u16, kind: ForwardKind, bind_port: u16, host: &str, target_port: u16) -> (Arc<Connection>, CancellationToken, tokio::task::JoinHandle<Result<()>>) {
        let route = direct(target("127.0.0.1", port, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let rule = Forward {
            id: "f".into(), host_id: "h".into(), kind, bind_address: "127.0.0.1".into(), bind_port,
            target_address: host.into(), target_port,
        };
        let cancel = CancellationToken::new();
        let (sender, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(run_rule(connection.clone(), rule, cancel.clone(), move || {
            let _ = sender.send(());
        }));
        timeout(Duration::from_secs(5), ready).await.unwrap().unwrap();
        (connection, cancel, task)
    }

    async fn banner(mut stream: impl tokio::io::AsyncRead + Unpin) -> String {
        let mut head = [0u8; 8];
        timeout(Duration::from_secs(5), stream.read_exact(&mut head)).await.unwrap().unwrap();
        String::from_utf8_lossy(&head).into_owned()
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn local_and_dynamic_rules_reach_a_private_host() {
        let (_c, cancel, task) = start(22025, ForwardKind::Local, 28101, "ssh-private", 22).await;
        assert_eq!(banner(TcpStream::connect(("127.0.0.1", 28101)).await.unwrap()).await, "SSH-2.0-");
        cancel.cancel();
        task.await.unwrap().unwrap();
        assert!(TcpStream::connect(("127.0.0.1", 28101)).await.is_err(), "the port must close");

        let (_c, cancel, _task) = start(22025, ForwardKind::Dynamic, 28102, "", 0).await;
        let socks = ProxyEndpoint { kind: ProxyKind::Socks5, address: "127.0.0.1".into(), port: 28102, username: String::new(), password: String::new(), approved: true };
        assert_eq!(banner(dial(Some(&socks), "ssh-private", 22).await.unwrap()).await, "SSH-2.0-");
        assert!(matches!(dial(Some(&socks), "ssh-private", 1).await, Err(Error::Proxy(_))));
        cancel.cancel();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn refused_local_forward_reports_server_policy() {
        let (_c, _cancel, task) = start(22029, ForwardKind::Local, 28104, "127.0.0.1", 22).await;
        let _stream = TcpStream::connect(("127.0.0.1", 28104)).await.unwrap();
        let result = timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
        assert!(matches!(result, Err(Error::ForwardDenied)), "{result:?}");
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn remote_rules_lead_back_here_and_stop() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.write_all(b"from-home\n").await;
            }
        });
        let (connection, cancel, task) = start(22022, ForwardKind::Remote, 28103, "127.0.0.1", port).await;
        let fetch = "timeout 3 bash -c 'head -1 < /dev/tcp/127.0.0.1/28103'";
        assert_eq!(connection.exec(fetch).await.unwrap().stdout, b"from-home\n");
        cancel.cancel();
        task.await.unwrap().unwrap();
        assert_ne!(connection.exec(fetch).await.unwrap().code, Some(0), "the server must stop listening");
    }
}

mod nas_tests {
    use hyper::Method;

    use super::*;
    use crate::{docker::{self, Docker}, ops::Sudo};

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn nas_storage_refresh_filters_volumes_and_raid_without_sudo() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        crate::ops::diagnostics::test_script(&connection).await;
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn nas_inventory_reports_independent_sources_and_no_smb_secrets() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        crate::ops::nas::test_script(&connection).await;
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn nas_smart_snapshot_uses_only_health_and_attributes() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        crate::ops::smart::test_script(&connection).await;
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn nas_compose_editor_finds_compose_without_docker_socket_access() {
        use crate::{compose::Document, ops::checked};
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let directory = format!("/tmp/qshell-{}", uuid::Uuid::new_v4());
        let path = format!("{directory}/compose.yml");
        let create = format!("test ! -w /var/run/docker.sock && mkdir {directory} && cat > {path}");
        let original = "services: {}\n";
        checked(connection.exec_with(&create, original.as_bytes()).await.unwrap()).unwrap();
        let doc = Document {
            name: "demo".into(),
            files: vec![path.clone()],
            directory,
            path,
        };
        let snap = doc.read(&connection).await.unwrap();
        let yaml = "services:\n  demo:\n    image: nginx\n";
        doc.check_or_save(&connection, yaml, &snap.revision, true,None).await.unwrap();
        assert_eq!(doc.read(&connection).await.unwrap().text, yaml);
        // Validate through the vendor CLI with the SSH password, without pulling images.
        let cmd = doc.command("validate").unwrap();
        checked(docker::run(&connection, &Sudo::default(), "nas", &cmd, b"").await.unwrap()).unwrap();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn refused_subsystem_returns_immediately_and_ssh_can_still_browse() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let channel = connection.open_session().await.unwrap();
        let result = timeout(Duration::from_secs(3), crate::sftp::start_subsystem(channel, "missing-sftp"))
            .await.expect("do not wait for an SFTP packet on a refused channel");
        assert!(matches!(result, Err(Error::SftpUnavailable)));
        let root = crate::sftp::browse::list(&connection, "/").await.unwrap();
        assert!(root.entries.iter().any(|e| e.is_dir && e.path == "/etc"));
        let home = crate::sftp::browse::list(&connection, "").await.unwrap();
        assert!(home.path.starts_with('/'));
        let invalid = crate::sftp::browse::list(&connection, "/'; exit 0; #").await;
        assert!(matches!(invalid, Err(Error::SshBrowse)));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn nas_file_channel_recovers_without_reconnecting_terminal_or_monitor() {
        use crate::{ops::monitor, sftp::Files, ssh::Sessions, vault::{SystemKeyStore, Vault}};
        let db = Arc::new(Db::in_memory());
        let vault = Vault::new(Box::new(SystemKeyStore));
        let sessions = Sessions::default();
        let (id, _) = sessions.add_quick("qshell@127.0.0.1:22029", Some(PASSWORD.into())).unwrap();
        let script = Script::new(&[]);
        let connection = sessions.get(&db, &vault, script.clone(), &id).await.unwrap();
        let mut terminal = Shell::open(connection.clone()).await;
        let cancel = tokio_util::sync::CancellationToken::new();
        let (tx, mut samples) = mpsc::unbounded_channel();
        let channel = connection.open_session().await.unwrap();
        let monitor = tokio::spawn(monitor::watch(connection.clone(), channel, cancel.clone(), move |s| tx.send(s).is_ok()));
        let files = Files::default();
        let get = || files.get(&sessions, &db, &vault, script.clone(), &id);
        let remote = get().await.unwrap();
        assert!(Arc::ptr_eq(&connection, &remote.connection));
        let home = files.list(&id, remote.clone(), "").await.unwrap();
        assert!(home.path.starts_with('/'));
        remote.sftp.close().await.unwrap();
        let (root, etc) = tokio::try_join!(
            files.list(&id, remote.clone(), "/"),
            files.list(&id, remote.clone(), "/etc"),
        ).unwrap();
        assert!(root.entries.iter().any(|e| e.is_dir && e.path == "/etc"));
        assert!(etc.entries.iter().any(|e| e.path == "/etc/passwd"));
        let renewed = get().await.unwrap();
        assert!(!Arc::ptr_eq(&remote, &renewed));
        assert!(Arc::ptr_eq(&connection, &renewed.connection));
        terminal.send("echo still-$((21*2))\r");
        terminal.until("still-42").await;
        timeout(Duration::from_secs(10), samples.recv()).await.unwrap().unwrap();
        cancel.cancel();
        timeout(Duration::from_secs(5), monitor).await.unwrap().unwrap().unwrap();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn docker_panel_reuses_the_prompted_password_only_on_its_own_connection() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Ask, HostSecret::default()));
        let script = Script::new(&[Some(PASSWORD)]);
        let connection = connect(Arc::new(Db::in_memory()), script.clone(), route).await.unwrap();
        let (docker, sudo) = (Docker::default(), Sudo::default());
        let get = async |path: &str| docker.call(&connection, &sudo, "nas", Method::GET, path, None).await;
        tokio::try_join!(
            get("/containers/json?all=1"),
            get("/images/json?digests=1"),
            get("/volumes"),
            get("/networks"),
        ).unwrap();
        let questions = script.asked();
        assert_eq!(questions.iter().filter(|q| matches!(q, Question::Password { .. })).count(), 1);

        // A new SSH session must not inherit the first session's login secret.
        let secret = HostSecret::new(None, Some(key("id_ed25519")));
        let route = direct(target("127.0.0.1", 22022, AuthKind::Key, secret));
        let other = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        assert!(matches!(sudo.password(&other, "nas").await, Err(Error::NeedsSudo)));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn rejected_login_password_falls_back_to_manual_sudo() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let sudo = Sudo::default();
        // Simulate a server with a separate sudo password.
        let mut login = connection.login_password.lock().await;
        login.as_mut().unwrap().value = zeroize::Zeroizing::new("wrong".into());
        drop(login);
        let check = || sudo.password(&connection, "nas");
        let (first, second) = tokio::join!(check(), check());
        assert!(matches!(first, Err(Error::NeedsSudo)));
        assert!(matches!(second, Err(Error::NeedsSudo)));
        assert!(connection.login_password.lock().await.is_none());
        sudo.unlock(&connection, "nas", PASSWORD.into()).await.unwrap();
        assert!(check().await.is_ok());
        sudo.clear();
        assert!(matches!(check().await, Err(Error::NeedsSudo)));
    }

    /// Docker sits outside the search path, needs root, and SSH forwarding is off.
    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn docker_is_found_on_a_synology_like_server() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let (docker, sudo) = (Docker::default(), Sudo::default());
        let version = async || docker.call(&connection, &sudo, "t", Method::GET, "/version", None).await;
        assert!(version().await.unwrap()["ApiVersion"].is_string(), "no extra password needed");

        // A shell in a container opens without asking and never shows the password.
        let body = serde_json::json!({ "Image": "redis:alpine", "Cmd": ["sleep", "600"] });
        docker
            .stream(&connection, &sudo, "t", Method::GET, "/images/redis:alpine/json", false, Default::default(), |_| true)
            .await
            .unwrap();
        let made = docker.call(&connection, &sudo, "t", Method::POST, "/containers/create", Some(&body)).await.unwrap();
        let id = made["Id"].as_str().unwrap();
        docker.call(&connection, &sudo, "t", Method::POST, &format!("/containers/{id}/start"), None).await.unwrap();
        let entry = docker::enter(&connection, &sudo, "t", id).await.unwrap();
        assert!(!entry.0.contains(PASSWORD) && entry.1.is_some());
        let mut shell = Shell::open_with(connection.clone(), Some(entry)).await;
        shell.send("echo in-$((40+2)); tty\r");
        shell.until("in-42").await;
        shell.until("/dev/pts/").await;
        assert!(!String::from_utf8_lossy(&shell.all).contains(PASSWORD), "password was echoed");
        assert!(String::from_utf8_lossy(&shell.all).contains("echo in-"), "typing must be visible again");
        docker.call(&connection, &sudo, "t", Method::DELETE, &format!("/containers/{id}?force=1"), None).await.unwrap();

        let compose = docker::script("$COMPOSE version");
        let output = sudo.run(&connection, "t", &compose, b"").await.unwrap();
        assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn servers_without_docker_say_so_without_asking_for_a_password() {
        let route = direct(target("127.0.0.1", 22026, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let result = Docker::default()
            .call(&connection, &Sudo::default(), "t", Method::GET, "/version", None)
            .await;
        assert!(matches!(result, Err(Error::Unsupported("Docker"))), "{result:?}");
    }
}

mod reuse_tests {
    use hyper::Method;

    use super::*;
    use crate::{docker::Docker, ops::Sudo};

    /// Counts sudo processes that belong to this SSH connection only, because
    /// other tests use the same server at the same time.
    async fn elevated(connection: &Connection) -> usize {
        let output = connection.exec("pgrep -P $PPID -x sudo | wc -l").await.unwrap();
        String::from_utf8_lossy(&output.stdout).trim().parse().unwrap()
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn elevated_requests_share_one_program() {
        let route = direct(target("127.0.0.1", 22029, AuthKind::Password, password(PASSWORD)));
        let connection = connect(Arc::new(Db::in_memory()), Script::new(&[]), route).await.unwrap();
        let (docker, sudo) = (Docker::default(), Sudo::default());
        let get = async |path: &str| docker.call(&connection, &sudo, "t", Method::GET, path, None).await;
        get("/version").await.unwrap();
        assert_eq!(elevated(&connection).await, 1);
        for _ in 0..10 {
            get("/containers/json").await.unwrap();
            // An error reply must not cost the link either.
            assert!(matches!(get("/containers/none/json").await, Err(Error::Command(_))));
        }
        assert_eq!(elevated(&connection).await, 1, "requests must reuse the program");

        // Killed from outside: the next request replaces it without an error.
        let sshd = connection.exec("echo $PPID").await.unwrap();
        let kill = format!("pkill -P {} -x sudo", String::from_utf8_lossy(&sshd.stdout).trim());
        let _ = sudo.run(&connection, "t", &kill, b"").await;
        get("/version").await.unwrap();

        docker.clear_idle();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(elevated(&connection).await, 0, "a lock must end elevated programs");
        get("/version").await.unwrap();
    }
}

/// A host entry can be changed to point to another machine. The sudo password
/// typed for the first one must not reach the second.
#[tokio::test]
#[ignore = "needs the servers in docker/test"]
async fn sudo_password_stays_with_its_server() {
    let sudo = crate::ops::Sudo::default();
    let open = async |port| {
        let host = target("127.0.0.1", port, AuthKind::Password, password(PASSWORD));
        let connection =
            connect(Arc::new(Db::in_memory()), Script::new(&[]), direct(host)).await.unwrap();
        *connection.login_password.lock().await = None;
        connection
    };
    let first = open(22026).await;
    sudo.unlock(&first, "host", PASSWORD.into()).await.unwrap();
    assert!(sudo.password(&first, "host").await.is_ok());
    let second = open(22029).await;
    assert!(matches!(sudo.password(&second, "host").await, Err(Error::NeedsSudo)));
}

/// Files and pairing codes from other people can hold a proxy command. It must
/// not run before the user has seen it.
#[tokio::test]
async fn imported_command_needs_approval() {
    use crate::{hosts, proxies, sync, vault};
    let device = || {
        let db = Db::in_memory();
        let vault = vault::Vault::new(Box::new(vault::tests::MemoryStore::default()));
        vault.initialize(&db).unwrap();
        (Arc::new(db), vault)
    };
    let mark = std::env::temp_dir().join(format!("qshell-{}", uuid::Uuid::new_v4()));
    let command = format!("echo ran > {}", mark.display());
    let (from, from_vault) = device();
    let proxy = serde_json::json!({ "kind": "command", "address": command, "port": 0 });
    let proxy = proxies::save(&from, &from_vault, serde_json::from_value(proxy).unwrap()).unwrap();
    assert!(proxies::is_approved(&from, &command).unwrap(), "typed on this device");
    let host = serde_json::json!({
        "name": "Shared", "address": "example.com", "port": 22, "username": "root",
        "auth": "ask", "proxy": proxy.id,
    });
    hosts::save(&from, &from_vault, serde_json::from_value(host).unwrap()).unwrap();

    let (db, vault) = device();
    sync::merge(&db, &vault, sync::collect(&from, &from_vault, true).unwrap(), true).unwrap();
    let host = hosts::list(&db).unwrap().remove(0);
    let proxy = proxies::get(&db, &proxy.id).unwrap();

    // The latency and proxy tests never ask, so they must refuse.
    let endpoint = crate::ssh::endpoint(&db, &vault, &proxy).unwrap();
    let refused = crate::ssh::dial::dial(Some(&endpoint), "example.com", 22).await;
    assert!(matches!(refused, Err(Error::CommandNotApproved)));

    let no = Script::new(&[None]);
    let result = crate::ssh::Sessions::default().get(&db, &vault, no.clone(), &host.id).await;
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(matches!(&no.asked()[..], [Question::Command { command: shown, .. }] if *shown == command));
    assert!(!mark.exists(), "the command ran without approval");

    let yes = Script::new(&[Some("run")]);
    let sessions = crate::ssh::Sessions::default();
    let run = sessions.get(&db, &vault, yes, &host.id);
    let _ = timeout(Duration::from_secs(10), run).await;
    assert!(mark.exists(), "an approved command runs");
    assert!(proxies::is_approved(&db, &command).unwrap());
    assert!(!proxies::is_approved(&db, &format!("{command} ")).unwrap(), "a changed one asks again");
    let _ = std::fs::remove_file(&mark);
}
