use cyb_core::{
    GraphSession,
    robot::{
        remote::{self, SignedAction, Transport},
        *,
    },
};
use cybergraph::{
    Particle,
    native::{Event, NativeNode, Operation},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};
fn hash(bytes: &[u8]) -> Particle {
    *cyber_hemera::hash(bytes).as_bytes()
}
fn key(n: u8) -> VaultKey {
    VaultKey::new(
        format!("test-{n}"),
        Arc::new(neuron_node::KeyVault::new(
            mudra::SigningKey::from_bytes((&[n; 32]).into()).unwrap(),
        )),
    )
    .unwrap()
}
fn attach(registry: &Registry, key: &VaultKey, net: u8, request: u8) -> Particle {
    registry
        .attach(
            [request; 32],
            NetworkRef::Native([net; 32]),
            [9; 32],
            key,
            vec!["desktop".into(), "phone".into()],
            None,
        )
        .unwrap();
    binding_id(
        &SubjectRef::Native(key.subject()),
        &NetworkRef::Native([net; 32]),
    )
    .unwrap()
}
struct Peer {
    node: NativeNode,
    receipts: BTreeMap<String, Value>,
    posts: usize,
    lost: bool,
    hidden: bool,
    wrong_network: bool,
    wrong_receipt: bool,
    bytes: Vec<Vec<u8>>,
}
impl Peer {
    fn new(path: &std::path::Path) -> Self {
        Self {
            node: NativeNode::open(path, b"outbox-peer").unwrap(),
            receipts: BTreeMap::new(),
            posts: 0,
            lost: false,
            hidden: false,
            wrong_network: false,
            wrong_receipt: false,
            bytes: vec![],
        }
    }
}
impl Transport for Peer {
    fn capabilities(&mut self) -> Result<Value> {
        Ok(json!({
            "schema":"neuron/native-capabilities/1","profile":remote::PROFILE,
            "network":remote::hex(&[if self.wrong_network{2}else{1};32]),"authenticated":true,
            "kinds":["native/signal","native/pay"],"idempotency":"network-subject-request/1",
            "receipt":"/v3/receipt/{subject}/{request}","max_envelope_bytes":8*1024*1024
        }))
    }
    fn lookup(&mut self, path: &str) -> Result<Option<Value>> {
        Ok(if self.hidden {
            None
        } else {
            self.receipts.get(path).cloned()
        })
    }
    fn submit(&mut self, request: Particle, bytes: &[u8]) -> Result<Value> {
        self.posts += 1;
        self.bytes.push(bytes.to_vec());
        let envelope = SignedAction::decode(bytes).unwrap();
        assert_eq!(envelope.action.request, request);
        let subject = envelope.action.context.subject.native().unwrap();
        let NetworkRef::Native(network) = envelope.action.context.network else {
            panic!()
        };
        let derived = hash(
            &serde_json::to_vec(&("neuron/native-request/1", network, subject, request)).unwrap(),
        );
        let signal = foculus::signal_codec::decode_signal(&envelope.action.payload).unwrap();
        let receipt = self
            .node
            .accept(
                Some(derived),
                Operation::Events(vec![Event::Signal(signal)]),
                42,
            )
            .map_err(|e| e.to_string())?;
        let value = json!({"schema":"neuron/native-receipt/1","profile":remote::PROFILE,
            "network":remote::hex(&network),"subject":remote::hex(&subject),"request":remote::hex(&request),"native_request":remote::hex(&derived),
            "envelope":remote::hex(&hash(bytes)),"state":"accepted",
            "receipt":{"ok":true,"request_id":remote::hex(&receipt.request_id),"height":receipt.height,"root":remote::hex(&receipt.root),"applied":receipt.applied}
        });
        self.receipts.insert(
            format!(
                "/v3/receipt/{}/{}",
                remote::hex(&subject),
                remote::hex(&request)
            ),
            value.clone(),
        );
        if self.lost {
            self.lost = false;
            return Err("lost response after acceptance".into());
        }
        let mut value = value;
        if self.wrong_receipt {
            value["network"] = remote::hex(&[99; 32]).into();
        }
        Ok(value)
    }
}
#[test]
fn lost_result_restarts_and_revocation_allows_only_exact_read_only_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let a = key(7);
    let b = key(8);
    let mut peer = Peer::new(&dir.path().join("peer"));
    peer.lost = true;
    let binding;
    {
        let mut session = GraphSession::open(dir.path().join("local")).unwrap();
        let registry = Registry::from_database(session.database()).unwrap();
        binding = attach(&registry, &a, 1, 1);
        let other = attach(&registry, &b, 2, 2);
        registry
            .cast_signal(
                &mut session,
                &a,
                binding,
                0,
                [3; 32],
                [([4; 32], [5; 32], 1), ([4; 32], [6; 32], 2)],
            )
            .unwrap();
        let page = registry.native_page(binding).unwrap();
        assert!(
            registry
                .advance_native_cursor(binding, page.last().unwrap().0)
                .is_err()
        );
        registry.select([4; 32], Some(other)).unwrap();
        assert!(
            registry
                .deliver_native([3; 32], Some(&a), [1; 32], &mut peer)
                .is_err()
        );
        assert_eq!(peer.node.height(), 1);
        assert!(registry.native_receipt([3; 32]).unwrap().is_none());
        registry
            .set_state([5; 32], binding, 0, BindingState::Revoked)
            .unwrap();
    }
    let session = GraphSession::open(dir.path().join("local")).unwrap();
    let registry = Registry::from_database(session.database()).unwrap();
    let receipt = registry
        .deliver_native([3; 32], None, [1; 32], &mut peer)
        .unwrap();
    assert_eq!(receipt.height, 1);
    assert_eq!(peer.posts, 1);
    let page = registry.native_page(binding).unwrap();
    registry
        .advance_native_cursor(binding, page.last().unwrap().0)
        .unwrap();
    assert!(registry.native_page(binding).unwrap().is_empty());
    assert_eq!(registry.native_receipt([3; 32]).unwrap().unwrap(), receipt);
    assert_eq!(peer.node.block(1).unwrap().unwrap().signal.links.len(), 2);
}
#[test]
fn exact_retransmission_is_scoped_and_never_grants_generic_or_revoked_work() {
    let dir = tempfile::tempdir().unwrap();
    let a = key(7);
    let mut session = GraphSession::ephemeral();
    let registry = Registry::from_database(session.database()).unwrap();
    let binding = attach(&registry, &a, 1, 1);
    registry
        .cast_signal(
            &mut session,
            &a,
            binding,
            0,
            [2; 32],
            [([4; 32], [5; 32], 1)],
        )
        .unwrap();
    let mut peer = Peer::new(&dir.path().join("peer"));
    peer.wrong_network = true;
    assert!(
        registry
            .deliver_native([2; 32], Some(&a), [1; 32], &mut peer)
            .is_err()
    );
    assert_eq!(peer.posts, 0);
    peer.wrong_network = false;
    peer.lost = true;
    peer.hidden = true;
    assert!(
        registry
            .deliver_native([2; 32], Some(&a), [1; 32], &mut peer)
            .is_err()
    );
    assert!(
        registry
            .deliver_native([2; 32], Some(&a), [2; 32], &mut peer)
            .is_err()
    );
    registry
        .deliver_native([2; 32], Some(&a), [1; 32], &mut peer)
        .unwrap();
    assert_eq!(peer.posts, 2);
    assert_eq!(peer.bytes[0], peer.bytes[1]);
    assert_eq!(peer.node.height(), 1);
    let tool = registry
        .admit([3; 32], binding, "host-tool", vec![8])
        .unwrap();
    registry.dispatch(&tool, &a, |_, _| ()).unwrap();
    assert!(registry.native_envelope([3; 32]).is_err());
    registry
        .cast_signal(
            &mut session,
            &a,
            binding,
            0,
            [4; 32],
            [([5; 32], [6; 32], 1)],
        )
        .unwrap();
    registry
        .set_state([5; 32], binding, 0, BindingState::Suspended)
        .unwrap();
    assert!(
        registry
            .deliver_native([4; 32], Some(&a), [1; 32], &mut peer)
            .is_err()
    );
    assert_eq!(peer.posts, 2);
    registry
        .set_state([6; 32], binding, 1, BindingState::Attached)
        .unwrap();
    assert!(
        registry
            .deliver_native([4; 32], Some(&a), [1; 32], &mut peer)
            .is_err()
    );
    assert_eq!(peer.posts, 2);
}
#[test]
fn payment_and_linking_share_one_sequence_and_wrong_receipts_cannot_advance_it() {
    let dir = tempfile::tempdir().unwrap();
    let a = key(7);
    let mut session = GraphSession::ephemeral();
    let registry = Registry::from_database(session.database()).unwrap();
    let binding = attach(&registry, &a, 1, 1);
    assert!(
        registry
            .pay_signal(&mut session, &a, binding, 0, [8; 32], [5; 32], 1)
            .is_err()
    );
    assert!(registry.attempt([8; 32]).unwrap().is_none());
    registry
        .cast_signal(
            &mut session,
            &a,
            binding,
            0,
            [2; 32],
            [(hash(b"zheng"), hash(b"pussy"), 100)],
        )
        .unwrap();
    registry
        .pay_signal(&mut session, &a, binding, 0, [3; 32], [5; 32], 30)
        .unwrap();
    registry
        .cast_signal(
            &mut session,
            &a,
            binding,
            0,
            [4; 32],
            [([4; 32], [5; 32], 1)],
        )
        .unwrap();
    let mut peer = Peer::new(&dir.path().join("peer"));
    peer.wrong_receipt = true;
    assert!(
        registry
            .deliver_native([2; 32], Some(&a), [1; 32], &mut peer)
            .is_err()
    );
    assert!(registry.native_receipt([2; 32]).unwrap().is_none());
    let page = registry.native_page(binding).unwrap();
    assert!(
        registry
            .advance_native_cursor(binding, page.last().unwrap().0)
            .is_err()
    );
    peer.wrong_receipt = false;
    for request in [2, 3, 4] {
        registry
            .deliver_native([request; 32], Some(&a), [1; 32], &mut peer)
            .unwrap();
    }
    assert_eq!(
        (
            peer.node.height(),
            peer.node.balance(&a.subject()),
            peer.node.balance(&[5; 32])
        ),
        (3, 70, 30)
    );
    assert_eq!(session.native_balance(&a.subject()), 70);
    for height in 1..=3 {
        let signal = peer.node.block(height).unwrap().unwrap().signal;
        assert_eq!(signal.step, height - 1);
        assert_eq!(signal.network, [1; 32]);
    }
    registry
        .advance_native_cursor(binding, page.last().unwrap().0)
        .unwrap();
}
#[test]
fn legacy_marks_are_retained_without_manufacturing_delivery_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relayed");
    let bytes = b"old-native-neuron 123\n";
    std::fs::write(&path, bytes).unwrap();
    let session = GraphSession::ephemeral();
    let registry = Registry::from_database(session.database()).unwrap();
    registry.import_relay_marks(&path).unwrap();
    assert!(path.is_dir());
    assert_eq!(std::fs::read(path.join("source")).unwrap(), bytes);
    registry.import_relay_marks(&path).unwrap();
    let other = GraphSession::ephemeral();
    assert!(
        Registry::from_database(other.database())
            .unwrap()
            .import_relay_marks(&path)
            .is_err()
    );
    assert!(registry.robot().unwrap().attachments.is_empty());
}
