use cyb_core::{GraphSession, native_mirror::Mirror, robot::remote};
use cybergraph::{
    CyberlinkRecord, Signal,
    native::{Event, NativeNode, Operation},
};
use serde_json::{Value, json};
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn hash(bytes: &[u8]) -> [u8; 32] {
    *cyber_hemera::hash(bytes).as_bytes()
}
fn page(peer: &NativeNode, after: Option<u64>) -> Value {
    let entries:Vec<_>=peer.history_view(after,16).unwrap().into_iter().map(|entry|json!({
        "receipt":{"ok":true,"request_id":remote::hex(&entry.receipt.request_id),"root":remote::hex(&entry.receipt.root),"position":entry.receipt.position,"height":entry.receipt.height},
        "operation":hex(&entry.operation),"signals":entry.signals.iter().map(|s|hex(&foculus::signal_codec::encode_signal(s).unwrap())).collect::<Vec<_>>()
    })).collect();
    let next = entries
        .last()
        .and_then(|v| v["receipt"]["position"].as_u64());
    json!({"schema":"neuron/native-history/1","profile":remote::PROFILE,"network":remote::hex(&[1;32]),"after":after,"entries":entries,"next":next})
}
fn signal() -> Signal {
    Signal {
        neuron: [7; 32],
        network: [1; 32],
        links: vec![CyberlinkRecord {
            neuron: [7; 32],
            from: hash(b"zheng"),
            to: hash(b"pussy"),
            token: [0; 32],
            amount: 100,
            valence: 1,
            height: 17,
        }],
        step: 0,
        prev: [0; 32],
        height: 17,
        delta_pi: vec![],
        box_moves: vec![],
        proof: Some(
            foculus::prove_pay(&foculus::PayStatement {
                content_id: [8; 32],
                total_out: 1,
                leg_count: 1,
            })
            .unwrap(),
        ),
    }
}
#[test]
fn full_history_preserves_signal_proof_and_payment_without_executing_host_credit() {
    let dir = tempfile::tempdir().unwrap();
    let mut peer = NativeNode::open(&dir.path().join("peer"), b"mirror-peer").unwrap();
    peer.accept(
        Some([1; 32]),
        Operation::Events(vec![Event::LocalCredit {
            neuron: [9; 32],
            token: [0; 32],
            amount: 1000,
            focus: 1000,
            reason: [1; 32],
        }]),
        1,
    )
    .unwrap();
    let original = foculus::signal_codec::encode_signal(&signal()).unwrap();
    peer.accept(
        Some([2; 32]),
        Operation::Events(vec![Event::Signal(signal())]),
        2,
    )
    .unwrap();
    peer.accept(
        Some([3; 32]),
        Operation::Pay {
            from: [7; 32],
            to: [8; 32],
            amount: 30,
        },
        3,
    )
    .unwrap();
    let value = page(&peer, None);
    let mirror = Mirror::new([1; 32]);
    {
        let mut local = GraphSession::open(dir.path().join("local")).unwrap();
        let result = mirror.ingest(&mut local, &value).unwrap();
        assert_eq!((result.signals, result.observations), (2, 3));
        assert_eq!(local.native_balance(&[7; 32]), 70);
        assert_eq!(local.native_balance(&[8; 32]), 30);
        assert!(!local.graph().bbg.state.neurons.contains_key(&[9; 32]));
        assert_eq!(
            foculus::signal_codec::encode_signal(&local.graph().chains[&[7; 32]].entries[&0])
                .unwrap(),
            original
        );
        assert_eq!(mirror.cursor(&local).unwrap(), Some(3));
    }
    let mut local = GraphSession::open(dir.path().join("local")).unwrap();
    let result = mirror.ingest(&mut local, &value).unwrap();
    assert_eq!((result.signals, result.observations), (0, 0));
    assert_eq!(local.len(), 2);
    let mut wrong = value.clone();
    wrong["entries"][0]["receipt"]["root"] = remote::hex(&[99; 32]).into();
    assert!(mirror.ingest(&mut local, &wrong).is_err());
}
#[test]
fn malformed_tail_is_rejected_before_any_prefix_and_networks_have_independent_cursors() {
    let dir = tempfile::tempdir().unwrap();
    let mut peer = NativeNode::open(&dir.path().join("peer"), b"mirror-peer").unwrap();
    peer.accept(
        Some([1; 32]),
        Operation::Events(vec![Event::Signal(signal())]),
        1,
    )
    .unwrap();
    peer.accept(
        Some([2; 32]),
        Operation::Pay {
            from: [7; 32],
            to: [8; 32],
            amount: 30,
        },
        2,
    )
    .unwrap();
    let mut value = page(&peer, None);
    let mirror = Mirror::new([1; 32]);
    let mut local = GraphSession::ephemeral();
    value["entries"][1]["signals"][0] = "bad encoding".into();
    assert!(mirror.ingest(&mut local, &value).is_err());
    assert!(local.is_empty());
    assert_eq!(mirror.cursor(&local).unwrap(), None);
    value = page(&peer, None);
    value["next"] = 10.into();
    assert!(mirror.ingest(&mut local, &value).is_err());
    assert!(local.is_empty());
    value = page(&peer, None);
    assert!(Mirror::new([2; 32]).ingest(&mut local, &value).is_err());
    mirror.ingest(&mut local, &value).unwrap();
    assert_eq!(Mirror::new([2; 32]).cursor(&local).unwrap(), None);
}
#[test]
fn native_before_observation_crash_retries_exact_signal_and_keeps_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let mut peer = NativeNode::open(&dir.path().join("peer"), b"mirror-peer").unwrap();
    peer.accept(
        Some([1; 32]),
        Operation::Events(vec![Event::Signal(signal())]),
        1,
    )
    .unwrap();
    let value = page(&peer, None);
    {
        let mut local = GraphSession::open(dir.path().join("local")).unwrap();
        local.commit_public(signal()).unwrap();
    }
    let mut local = GraphSession::open(dir.path().join("local")).unwrap();
    let mirror = Mirror::new([1; 32]);
    assert_eq!(mirror.cursor(&local).unwrap(), None);
    let result = mirror.ingest(&mut local, &value).unwrap();
    assert_eq!((result.signals, result.observations), (0, 1));
    assert_eq!(local.len(), 1);
    assert_eq!(local.native_balance(&[7; 32]), 100);
}
