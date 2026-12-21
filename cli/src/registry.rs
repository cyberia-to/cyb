//! Headless adapter for the same robot configuration used by the GUI.
use cyb_core::{
    GraphSession,
    robot::{Registry, host::Host},
};
pub fn open() -> Result<(GraphSession, Registry, Host), String> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or("HOME is missing")?;
    let directory = home.join("cyb");
    let session = GraphSession::open(directory.join("graph.log")).map_err(|e| e.to_string())?;
    session
        .import_texts(directory.join("particles.jsonl"))
        .map_err(|e| e.to_string())?;
    let registry = Registry::from_database(session.database())?;
    let host = Host::new(
        home,
        directory,
        std::env::var("CYB_DEVICE").unwrap_or("local-device".into()),
    )?;
    let report = host.initialize(&registry)?;
    for warning in report.warnings {
        eprintln!("{warning}");
    }
    Ok((session, registry, host))
}
pub fn command(args: &[String]) -> Result<(), String> {
    let (_session, registry, host) = open()?;
    let json = args.iter().any(|s| s == "--json");
    let words: Vec<_> = args
        .iter()
        .filter(|s| s.as_str() != "--json")
        .map(String::as_str)
        .collect();
    let text = host.execute(&registry, &words)?;
    if json {
        println!(
            "{}",
            serde_json::to_string(&registry.robot()?).map_err(|e| e.to_string())?
        );
    } else {
        println!("{text}");
    }
    Ok(())
}
/// These graph views are meaningful with no attached key or a foreign selection.
pub fn read_only(args: &[String]) -> Option<Result<(), String>> {
    let command = args.first()?.as_str();
    if !matches!(
        command,
        "query" | "log" | "state" | "axons" | "edges" | "pull"
    ) {
        return None;
    }
    Some((|| {
        let (mut session, _, _) = open()?;
        read_into(&mut session, args).expect("recognized graph command")
    })())
}
pub fn read_into(session: &mut GraphSession, args: &[String]) -> Option<Result<(), String>> {
    let command = args.first()?.as_str();
    if !matches!(
        command,
        "query" | "log" | "state" | "axons" | "edges" | "pull"
    ) {
        return None;
    }
    Some((|| {
        match command {
            "query" if args.len() == 1 => super::show_nodes(session),
            "query" => {
                let script = args[1..].join(" ");
                let result = session.query(&script).map_err(|e| format!("{e:?}"))?;
                super::print_table(&result.columns, &result.rows);
            }
            "log" => super::show_log(session),
            "axons" | "edges" => super::show_axons(session),
            "state" => println!(
                "{} nodes · {} axons · {} signals",
                session.nodes().len(),
                session.axons().len(),
                session.len()
            ),
            "pull" if args.len() == 2 => {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(&args[1])
                    .map_err(|e| e.to_string())?
                    .take(64 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if bytes.len() > 64 * 1024 * 1024 {
                    return Err("peer snapshot exceeds 64 MiB".into());
                }
                let n = session.absorb(&bytes).map_err(|e| e.to_string())?;
                println!("observed {n} signals");
            }
            "pull" => return Err("usage: cy pull SNAPSHOT_FILE".into()),
            _ => unreachable!(),
        }
        Ok(())
    })())
}
