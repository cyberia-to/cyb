use std::{path::Path,process::Command};
use cyb_core::{GraphSession,robot::{Registry,host::Host,remote}};
use serde_json::Value;
fn run(home:&Path,args:&[&str])->std::process::Output{Command::new(env!("CARGO_BIN_EXE_cy")).args(args).env("HOME",home).output().unwrap()}
fn ok(home:&Path,args:&[&str])->String{let out=run(home,args);assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));String::from_utf8(out.stdout).unwrap()}
fn state(home:&Path)->Value{serde_json::from_str(&ok(home,&["neuron","--json"])).unwrap()}
fn selected(value:&Value)->String{let bytes:Vec<u8>=serde_json::from_value(value["selected"].clone()).unwrap();bytes.iter().map(|b|format!("{b:02x}")).collect()}
#[test]
fn headless_attachments_drive_signed_authorship_and_watch_only_views_need_no_key(){
    let dir=tempfile::tempdir().unwrap();let home=dir.path();let net_a=remote::hex(&[1;32]);let net_b=remote::hex(&[2;32]);
    ok(home,&["query"]);assert!(!home.join("cyb/mnemonic").exists());
    ok(home,&["neuron","create","a",&net_a]);let first=selected(&state(home));
    ok(home,&["neuron","devices",&first,"desktop,phone"]);
    ok(home,&["link","one","two"]);
    ok(home,&["neuron","create","b",&net_b]);let second=selected(&state(home));assert_ne!(first,second);
    ok(home,&["link","three","four"]);
    let data=state(home);assert_eq!(data["attachments"].as_array().unwrap().len(),2);
    let first_subject;
    {
        let session=GraphSession::open(home.join("cyb/graph.log")).unwrap();let registry=Registry::from_database(session.database()).unwrap();
        let robot=registry.robot().unwrap();let a=robot.attachment(remote::parse_id(&first).unwrap()).unwrap();
        first_subject=a.binding.subject.native().unwrap();assert_eq!(a.devices,["desktop","phone"]);
        assert_eq!(session.graph().chains[&first_subject].entries[&0].network,[1;32]);
        let b=robot.selected().unwrap().binding.subject.native().unwrap();assert_eq!(session.graph().chains[&b].entries[&0].network,[2;32]);
    }
    ok(home,&["neuron","watch-foreign","cosmos","bostrom1unchanged","bostrom"]);
    assert!(!run(home,&["link","forged","author"]).status.success());ok(home,&["log"]);ok(home,&["query"]);
    ok(home,&["neuron","watch",&remote::hex(&[9;32]),&net_a]);ok(home,&["id"]);
    assert!(!run(home,&["link","watch","write"]).status.success());
    ok(home,&["neuron","use",&first]);ok(home,&["neuron","suspend",&first]);
    assert!(!run(home,&["link","suspended","write"]).status.success());
    assert!(!home.join("cyb/mnemonic").exists());
    let session=GraphSession::open(home.join("cyb/graph.log")).unwrap();assert_eq!(session.len(),2);assert!(session.graph().chains.contains_key(&first_subject));
}
#[test]
fn legacy_bootstrap_preserves_preseeded_selection_and_invalid_device_creates_no_key(){
    let dir=tempfile::tempdir().unwrap();let home=dir.path();
    ok(home,&["neuron","create","public",&remote::hex(&[1;32])]);let selected_before=selected(&state(home));
    ok(home,&["identity","create"]);let data=state(home);assert_eq!(selected(&data),selected_before);assert_eq!(data["attachments"].as_array().unwrap().len(),2);
    let output=Command::new(env!("CARGO_BIN_EXE_cy")).args(["neuron","create","bad"]).env("HOME",home).env("CYB_DEVICE","bad\ndevice").output().unwrap();
    assert!(!output.status.success());assert!(!home.join("cyb/keys/bad.mnemonic").exists());
    std::fs::write(home.join("cyb/mnemonic"),b"invalid retained custody").unwrap();
    assert_eq!(selected(&state(home)),selected_before);
    ok(home,&["link","still","controlled"]);
    assert!(Host::new(home.into(),home.join("cyb"),"bad\ndevice".into()).is_err());
}
#[test]
fn historical_claim_does_not_grant_a_new_signal_author(){
    let dir=tempfile::tempdir().unwrap();let home=dir.path();ok(home,&["neuron","create","reporter",&remote::hex(&[1;32])]);
    let key=mudra::SigningKey::from_bytes((&[19;32]).into()).unwrap();
    let foreign_native=mudra::claim::neuron_of(&mudra::cosmos::compressed(key.verifying_key()));
    let claim=mudra::claim::create(&key,mudra::cosmos::PUSSY,foreign_native).unwrap();
    ok(home,&["bind",&claim.encode()]);
    let session=GraphSession::open(home.join("cyb/graph.log")).unwrap();let registry=Registry::from_database(session.database()).unwrap();
    let reporter=registry.robot().unwrap().selected().unwrap().binding.subject.native().unwrap();
    assert_ne!(reporter,foreign_native);assert!(!session.graph().chains.contains_key(&foreign_native));
    assert_eq!(session.graph().chains[&reporter].entries[&0].links.len(),2);
}
#[test]
fn local_wallet_actions_keep_the_captured_network_and_deny_watch_only(){
    let dir=tempfile::tempdir().unwrap();let home=dir.path();ok(home,&["neuron","create","payer",&remote::hex(&[7;32])]);
    ok(home,&["fund","CYB","100"]);ok(home,&["send","bob","CYB","10"]);
    {
        let session=GraphSession::open(home.join("cyb/graph.log")).unwrap();assert_eq!(session.len(),1);
        assert_eq!(session.signals()[0].network,[7;32]);assert!(session.signals()[0].proof.is_some());
    }
    ok(home,&["neuron","watch",&remote::hex(&[8;32]),&remote::hex(&[7;32])]);
    assert!(!run(home,&["fund","CYB","1"]).status.success());
    assert!(!run(home,&["send","bob","CYB","1"]).status.success());
}
#[test]
fn empty_repl_can_manage_attachments_without_an_ambient_identity() {
    use std::io::Write;
    let dir=tempfile::tempdir().unwrap();
    let mut child=Command::new(env!("CARGO_BIN_EXE_cy")).env("HOME",dir.path())
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let net=remote::hex(&[6;32]);
    writeln!(child.stdin.take().unwrap(),"query\nneuron name robot-one\nneuron create first {net}\nlink a b\nneuron watch-foreign cosmos address network\nlink denied write\nquery\nneuron create second {net}\nlink c d\nquit").unwrap();
    let output=child.wait_with_output().unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    let session=GraphSession::open(dir.path().join("cyb/graph.log")).unwrap();
    assert_eq!(session.len(),2);assert_eq!(session.graph().chains.len(),2);
    assert_eq!(Registry::from_database(session.database()).unwrap().robot().unwrap().name,"robot-one");
    assert!(!dir.path().join("cyb/mnemonic").exists());
}
