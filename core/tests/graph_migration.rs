use cyb_core::graph_session::SessionError;
use cyb_core::{GraphSession, MoneyWallet};
use foculus::encode_signal_frame;

#[test]
fn native_and_neuron_publish_into_one_database_without_clobbering() {
    use neuron_node::{Grant, GrantHandle, Graph, KeyVault, LocalAuthority, Rune, SigningVault};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bbg");
    let key = || KeyVault::new(mudra::SigningKey::from_bytes((&[7u8; 32]).into()).unwrap());
    let id = key().subject();
    let authority = || {
        LocalAuthority::new(
            key(),
            GrantHandle::new(Grant {
                neuron: id,
                network: [3; 32],
                policy: [4; 32],
                epoch: 0,
                revision: 0,
                enabled: true,
                acts: Default::default(),
                progs: None,
            })
            .unwrap(),
        )
        .unwrap()
    };
    {
        let mut session = GraphSession::open(&path).unwrap();
        let agent = neuron_engine::Neuron::with_authority(
            Graph::from_database(session.database()),
            Rune,
            authority(),
        );
        agent.activate(id, [3; 32], [4; 32], 1000).unwrap();
        let before = agent.inspect(id).unwrap().root;
        session.link(id, [5; 32], [6; 32]).unwrap();
        assert_eq!(agent.inspect(id).unwrap().root, before);
        let mut stale = GraphSession::from_database(session.database()).unwrap();
        session.link(id, [5; 32], [7; 32]).unwrap();
        assert!(
            stale.link([8; 32], [5; 32], [9; 32]).is_err(),
            "stale coordinator must fail its head CAS"
        );
    }
    let session = GraphSession::open(&path).unwrap();
    let agent = neuron_engine::Neuron::with_authority(
        Graph::from_database(session.database()),
        Rune,
        authority(),
    );
    assert_eq!(agent.inspect(id).unwrap().state.neuron, id);
    assert_eq!(session.len(), 2);
    assert_eq!(session.graph().bbg.state.signals.len(), 2);
}

#[test]
fn strict_legacy_import_preserves_source_multi_neuron_headers_and_rejects_damage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph.log");
    let mut source = GraphSession::ephemeral();
    source.link([1; 32], [3; 32], [4; 32]).unwrap();
    source.link([2; 32], [4; 32], [5; 32]).unwrap();
    let wire: Vec<_> = source
        .signals()
        .iter()
        .flat_map(|s| encode_signal_frame(s))
        .collect();
    std::fs::write(&path, &wire).unwrap();
    {
        let mut session = GraphSession::open(&path).unwrap();
        assert_eq!(session.len(), 2);
        assert_eq!(session.graph().bbg.state.signals.len(), 2);
        assert_eq!(session.absorb(&wire).unwrap(), 0);
        session.link([1; 32], [5; 32], [6; 32]).unwrap();
    }
    assert_eq!(std::fs::read(path.join("source")).unwrap(), wire);
    assert!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .is_err()
    );
    assert_eq!(GraphSession::open(&path).unwrap().len(), 3);
    let target = dir.path().join("graph.log.bbg");
    let retained = dir.path().join("retained-bbg");
    std::fs::rename(&target, &retained).unwrap();
    assert!(GraphSession::open(&path).is_err());
    assert!(!target.exists());
    std::fs::rename(&retained, &target).unwrap();
    let broken = dir.path().join("broken.log");
    std::fs::write(&broken, &wire[..wire.len() - 1]).unwrap();
    assert!(GraphSession::open(&broken).is_err());
    assert!(!dir.path().join("broken.log.bbg").exists());
    let mut changed = wire.clone();
    changed.extend(encode_signal_frame(source.signals()[0]));
    std::fs::write(path.join("source"), &changed).unwrap();
    assert!(GraphSession::open(&path).is_err());
}

#[test]
fn durable_wallet_credit_retry_conflict_and_overflow_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bbg");
    let (owner, token, reason) = ([1; 32], [7; 32], [8; 32]);
    let mut wallet = MoneyWallet::new(owner);
    let root;
    {
        let mut session = GraphSession::open(&path).unwrap();
        wallet.fund_for_test(&mut session, token, 100).unwrap();
        wallet.send(&mut session, [2; 32], token, 10).unwrap();
        wallet
            .mint_settle_reward(&mut session, token, 25, reason)
            .unwrap();
        root = session.node().root();
    }
    let mut session = GraphSession::open(&path).unwrap();
    let mut wallet = MoneyWallet::restore(owner, &session).unwrap();
    wallet.sync_tip_local(&session);
    assert_eq!(wallet.balance(&session, &owner, &token), 115);
    wallet
        .mint_settle_reward(&mut session, token, 25, reason)
        .unwrap();
    assert_eq!(session.node().root(), root);
    assert!(
        wallet
            .mint_settle_reward(&mut session, token, 26, reason)
            .is_err()
    );
    assert!(
        session
            .credit_local(owner, token, u64::MAX, 0, [9; 32])
            .is_err()
    );
    assert_eq!(session.node().root(), root);
    assert_eq!(
        wallet.open_balance(&session, &owner, &token).unwrap().0,
        115
    );
    assert_eq!(wallet.tok_ledger.as_ref().unwrap().total_minted(&token), 25);
    assert_eq!(
        wallet.tok_ledger.as_ref().unwrap().balance(&owner, &token),
        25
    );
}

#[test]
fn text_sidecar_moves_into_shared_database_and_retires_its_writer_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bbg");
    let source = dir.path().join("particles.jsonl");
    let id = *cyber_hemera::hash(b"remember this").as_bytes();
    let hex = id.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let raw = format!("{{\"particle\":\"{hex}\",\"text\":\"remember this\",\"created\":42}}\n");
    std::fs::write(&source, &raw).unwrap();
    let report;
    {
        let session = GraphSession::open(&path).unwrap();
        report = session.import_texts(&source).unwrap().unwrap();
        let other = GraphSession::from_database(session.database()).unwrap();
        assert_eq!(other.text_archive().load().unwrap()[&id].created, Some(42));
        other
            .text_archive()
            .remember([23; 32], "another observation", None)
            .unwrap();
        assert_eq!(session.text_archive().load().unwrap().len(), 2);
    }
    assert!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(&source)
            .is_err()
    );
    assert_eq!(
        std::fs::read(source.join("source")).unwrap(),
        raw.as_bytes()
    );
    let session = GraphSession::open(&path).unwrap();
    assert_eq!(session.import_texts(&source).unwrap().unwrap(), report);
    assert_eq!(session.text_archive().load().unwrap().len(), 2);
    let empty = GraphSession::ephemeral();
    assert!(empty.import_texts(&source).is_err());
    assert!(empty.text_archive().load().unwrap().is_empty());
}

#[test]
fn signal_view_keeps_network_and_proof_and_reports_bad_batches() {
    let mut a = GraphSession::ephemeral();
    let mut signal = cyb_core::signal::SignalBuilder::new([1; 32])
        .link([2; 32], [3; 32], [4; 32], 1, 1)
        .build();
    signal.network = [9; 32];
    let statement = foculus::PayStatement {
        content_id: signal.content_id(),
        total_out: 1,
        leg_count: 1,
    };
    signal.proof = Some(foculus::prove_pay(&statement).unwrap());
    a.commit_public(signal.clone()).unwrap();
    let bytes = a.snapshot().unwrap();
    let mut b = GraphSession::ephemeral();
    assert_eq!(b.absorb(&bytes).unwrap(), 1);
    assert_eq!(
        foculus::signal_codec::encode_signal(b.signals()[0]).unwrap(),
        foculus::signal_codec::encode_signal(&signal).unwrap()
    );
    assert_eq!(b.absorb(&bytes).unwrap(), 0);
    signal.network = [10; 32];
    assert!(matches!(
        b.commit_public(signal),
        Err(SessionError::Equivocation)
    ));
    let mut empty = GraphSession::ephemeral();
    assert_eq!(
        empty.absorb(&bytes[..bytes.len() - 1]).unwrap_err().applied,
        0
    );
    assert!(empty.is_empty());
}
