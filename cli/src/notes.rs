//! Private note arguments never enter the generic public command journal.
use cyb_core::{
    PrivateNote,
    private_notes::{MAX_CATALOG, PrivateNotes},
    robot::*,
};
use std::io::Read;
use zeroize::Zeroizing;
type Result<T> = std::result::Result<T, String>;
pub fn command(args: &[String]) -> Result<()> {
    let (_session, registry, host) = super::registry::open()?;
    in_session(&registry, &host, args)
}
pub fn in_session(registry: &Registry, _host: &host::Host, args: &[String]) -> Result<()> {
    let mut words = args.iter().map(String::as_str).collect::<Vec<_>>();
    if words.is_empty() || words == ["help"] {
        println!(
            "notes [--attachment ID] status | import FILE | spend COMMITMENT TO AMOUNT | reconcile REQUEST"
        );
        return Ok(());
    }
    let robot = registry.robot()?;
    let attachment = if words.first() == Some(&"--attachment") {
        if words.len() < 3 {
            return Err("--attachment requires ID and command".into());
        }
        let id = host::lookup(registry, words[1])?;
        words.drain(..2);
        id
    } else {
        robot
            .selected
            .ok_or("select a controlled native attachment")?
    };
    let binding = robot.attachment(attachment).ok_or("missing attachment")?;
    let subject = binding
        .binding
        .subject
        .native()
        .ok_or("native private wallet profile required")?;
    let NetworkRef::Native(network) = binding.binding.network else {
        return Err("native private wallet network required".into());
    };
    enum Command {
        View,
        Import(Vec<PrivateNote>),
        Spend([u8; 32], [u8; 32], u64),
        Reconcile([u8; 32]),
    }
    let command = match words.as_slice() {
        ["status"] => Command::View,
        ["import", file] => {
            let mut bytes = Zeroizing::new(Vec::new());
            std::fs::File::open(file)
                .map_err(|e| e.to_string())?
                .take(MAX_CATALOG as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > MAX_CATALOG {
                return Err("private input size limit".into());
            }
            Command::Import(
                serde_json::from_slice(&bytes).map_err(|_| "malformed private note input")?,
            )
        }
        ["spend", note, to, amount] => Command::Spend(
            remote::parse_id(note)?,
            remote::parse_id(to)?,
            amount.parse().map_err(|_| "invalid note amount")?,
        ),
        ["reconcile", request] => Command::Reconcile(remote::parse_id(request)?),
        _ => return Err("invalid notes command; see cy notes help".into()),
    };
    let key = custody::load(std::path::Path::new(
        binding
            .key_ref
            .as_ref()
            .ok_or("attachment has no custody")?,
    ))?;
    let request = host::nonce()?;
    let operation = if matches!(command, Command::View) {
        "wallet-read"
    } else {
        "wallet-write"
    };
    // This durable request is printed before any effect, even on a lost result.
    if operation == "wallet-write" {
        eprintln!("private request {}", remote::hex(&request));
    }
    let result=registry.private_access(request,attachment,binding.binding.revision,&key.handle,operation,|vault|{
        let mut wallet=PrivateNotes::open(vault,subject,network)?;
        match command{
            Command::View=>serde_json::to_value(wallet.view()).map_err(|e|e.to_string()),
            Command::Import(notes)=>{wallet.import(request,&notes)?;Ok(serde_json::json!({"request":remote::hex(&request),"status":"imported"}))},
            Command::Spend(note,to,amount)=>{let signal=wallet.spend(request,note,to,amount)?;Ok(serde_json::json!({"request":remote::hex(&request),"signal":remote::hex(&signal),"status":"locally committed"}))},
            Command::Reconcile(original)=>Ok(serde_json::json!({"request":remote::hex(&original),"status":wallet.reconcile(original)?})),
        }
    })?;
    println!(
        "{}",
        serde_json::to_string(&result).map_err(|e| e.to_string())?
    );
    Ok(())
}
