use super::*;
use crate::worlds::{
    SharedGraphSession,
    body::{chainsync::ChainSync, relay::Relay},
};
use cyb_core::{
    GraphSession,
    robot::{NetworkRef, Registry, SubjectRef, binding_id, custody},
};
use std::{
    net::TcpListener,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread::JoinHandle,
};
struct Server {
    endpoint: Endpoint,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    _home: tempfile::TempDir,
}
impl Server {
    fn new(time: u64) -> Self {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("genesis.json"),serde_json::to_vec(&serde_json::json!({"chain_id":"spacepussy-test","genesis_time":time,"engine":"cybergraph+bbg","protocol":"soft3/spacepussy-test/v1"})).unwrap()).unwrap();
        let node =
            soft3::node::Node::open(home.path().to_path_buf(), "integration".into()).unwrap();
        let network = node.enable_authentication().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = Endpoint {
            name: format!("test-{time}"),
            url: format!("http://{}", listener.local_addr().unwrap()),
            network,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let thread = std::thread::spawn(move || {
            let node = Mutex::new(node);
            while !done.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => soft3::node::serve_connection(stream, &node).unwrap(),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("listener: {e}"),
                }
            }
        });
        Self {
            endpoint,
            stop,
            thread: Some(thread),
            _home: home,
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap();
    }
}
fn shared(session: GraphSession) -> SharedGraphSession {
    SharedGraphSession {
        session: Arc::new(Mutex::new(session)),
        version: Arc::new(AtomicU64::new(0)),
    }
}
#[test]
fn two_networks_real_http_relay_mirror_pay_and_restart_preserve_whole_actions() {
    let first = Server::new(100);
    let second = Server::new(200);
    assert_ne!(first.endpoint.network, second.endpoint.network);
    let dir = tempfile::tempdir().unwrap();
    let a = custody::create(&dir.path().join("a")).unwrap();
    let b = custody::create(&dir.path().join("b")).unwrap();
    let local = shared(GraphSession::open(dir.path().join("local")).unwrap());
    let registry = Registry::from_database(local.session.lock().unwrap().database()).unwrap();
    let mut bindings = Vec::new();
    for (n, key, server) in [(1, &a, &first), (2, &b, &second)] {
        registry
            .attach(
                [n; 32],
                NetworkRef::Native(server.endpoint.network),
                [9; 32],
                &key.handle,
                vec!["desktop".into(), "phone".into()],
                None,
            )
            .unwrap();
        bindings.push(
            binding_id(
                &SubjectRef::Native(key.handle.subject()),
                &NetworkRef::Native(server.endpoint.network),
            )
            .unwrap(),
        );
    }
    {
        let mut session = local.session.lock().unwrap();
        let reward = (
            *hemera::hash(b"zheng").as_bytes(),
            *hemera::hash(b"pussy").as_bytes(),
            100,
        );
        registry
            .cast_signal(&mut session, &a.handle, bindings[0], 0, [3; 32], [reward])
            .unwrap();
        registry
            .pay_signal(
                &mut session,
                &a.handle,
                bindings[0],
                0,
                [4; 32],
                b.handle.subject(),
                30,
            )
            .unwrap();
        registry
            .cast_signal(
                &mut session,
                &a.handle,
                bindings[0],
                0,
                [5; 32],
                [([4; 32], [5; 32], 1), ([4; 32], [6; 32], 2)],
            )
            .unwrap();
        registry
            .cast_signal(&mut session, &b.handle, bindings[1], 0, [6; 32], [reward])
            .unwrap();
    }
    registry.select([7; 32], Some(bindings[1])).unwrap();
    let hub = NetHub::default();
    *hub.states.lock().unwrap() = [&first, &second]
        .into_iter()
        .map(|s| NetState {
            name: s.endpoint.name.clone(),
            url: s.endpoint.url.clone(),
            network: Some(s.endpoint.network),
            profile: Some(remote::PROFILE.into()),
            ..Default::default()
        })
        .collect();
    let relay = Relay::default();
    relay.pass(&registry, &hub).unwrap();
    assert_eq!(
        relay.pending.load(Ordering::Relaxed),
        0,
        "{}",
        relay.error.lock().unwrap()
    );
    assert_eq!(relay.sent.load(Ordering::Relaxed), 4);
    assert!(registry.native_page(bindings[0]).unwrap().is_empty());
    for request in [3, 4, 5, 6] {
        assert!(registry.native_receipt([request; 32]).unwrap().is_some());
    }
    let observer = shared(GraphSession::open(dir.path().join("observer")).unwrap());
    let sync = ChainSync::default();
    sync.pass(&observer, &hub).unwrap();
    assert!(
        sync.error.lock().unwrap().is_empty(),
        "{}",
        sync.error.lock().unwrap()
    );
    assert_eq!(sync.absorbed.load(Ordering::Relaxed), 4);
    {
        let observed = observer.session.lock().unwrap();
        let authored = local.session.lock().unwrap();
        assert_eq!(observed.native_balance(&a.handle.subject()), 70);
        for (subject, chain) in &authored.graph().chains {
            for (step, signal) in &chain.entries {
                // snapshot carries canonical proof/network bytes, not reconstructed links.
                let target = &observed.graph().chains[subject].entries[step];
                assert_eq!(target.hash(), signal.hash());
                assert_eq!(target.network, signal.network);
                assert_eq!(target.links.len(), signal.links.len());
            }
        }
    }
    drop(observer);
    let observer = shared(GraphSession::open(dir.path().join("observer")).unwrap());
    let restored = ChainSync::default();
    restored.pass(&observer, &hub).unwrap();
    assert!(restored.error.lock().unwrap().is_empty());
    assert_eq!(restored.absorbed.load(Ordering::Relaxed), 0);
    relay.pass(&registry, &hub).unwrap();
    assert_eq!(relay.sent.load(Ordering::Relaxed), 4);
    let mut wrong = HttpTransport::new(Endpoint {
        network: second.endpoint.network,
        ..first.endpoint.clone()
    });
    assert!(wrong.verify().is_err());
}
